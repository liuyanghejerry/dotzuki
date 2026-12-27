pub(crate) fn splitmix64_seed(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let out = z ^ (z >> 31);
    if out == 0 {
        1
    } else {
        out
    }
}

impl RunnerGame {
    /// Boot the project: load the entry map (`opts.map` override or
    /// `game.entryMap`), spawn the player, and run the map's opening
    /// dispatch. A project with **no maps** boots dialogue-only: the entry
    /// scene's `main` storyline runs to completion, then the game idles.
    ///
    /// # Errors
    ///
    /// Fails when the entry map (or `--map` override) cannot be loaded, or
    /// when a map-less project has no entry scene.
    pub fn new(project: LoadedProject, opts: RunnerOptions) -> Result<Self> {
        Self::new_with_seed(project, opts, None)
    }

    /// Boot the project with an optional pre-opening [`RunnerSeed`] installed
    /// before the entry map's opening storylines (`on_enter` / `OnLoad` / `main`)
    /// execute, bypassing any boot Title Screen when `seed` is present.
    pub fn new_with_seed(
        project: LoadedProject,
        opts: RunnerOptions,
        seed: Option<RunnerSeed>,
    ) -> Result<Self> {
        let lang = if opts.lang.is_empty() {
            "en".to_string()
        } else {
            opts.lang
        };
        let (screen_w, screen_h) = project.manifest().screen_size();
        let player_sprite = load_walk_sheet(&project, "overworld/player/sheet.png");

        let mut camera = Camera::new(screen_w as f32, screen_h as f32);
        camera.smooth_factor = 0.0; // locked to the player

        #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
        let watcher = if opts.watch {
            ProjectWatcher::new(&watch_dirs(&project))
                .map_err(|e| log::warn!("hot-reload disabled: {e}"))
                .ok()
        } else {
            None
        };
        let mut audio = RunnerAudio::from_files_with_dir(
            project.files().as_ref(),
            project.data_root_rel(),
            project.manifest().audio_dir_rel(),
            !opts.headless,
        );
        if opts.pcm_audio {
            audio.set_pcm_render(true);
        }
        let save_path = opts
            .save_file
            .clone()
            .unwrap_or_else(|| project.root().join(DEFAULT_SAVE_FILE));

        let start_money = project
            .manifest()
            .shop
            .as_ref()
            .map(|s| s.start_money)
            .unwrap_or(DEFAULT_START_MONEY);
        let default_party_ids = Rc::new(
            project
                .manifest()
                .battle
                .as_ref()
                .and_then(|b| b.party.as_ref())
                .map(|p| {
                    if let Some(starting) = &p.starting {
                        starting.clone()
                    } else {
                        project
                            .table_dir_rel(&p.table)
                            .map(|dir| project.records.ids(&dir).to_vec())
                            .unwrap_or_default()
                    }
                })
                .unwrap_or_default(),
        );
        let default_inventory = Rc::new(
            project
                .manifest()
                .battle
                .as_ref()
                .and_then(|b| b.items.as_ref())
                .map(|i| i.starting.clone())
                .unwrap_or_default(),
        );
        let empty_vars = Rc::new(HashMap::new());

        let mut game = Self {
            project,
            screen_w,
            screen_h,
            map: None,
            retained: RetainedDraw::default(),
            camera,
            actor: OverworldActor::new(0, 0, 16),
            navigation: Navigator::default(),
            pending_destination: None,
            touch_ui: false,
            panel: None,
            pending_tap: None,
            host: host::Host::default(),
            navigation_failure: None,
            player_sprite,
            npc_sprites: HashMap::new(),
            npc_states: Vec::new(),
            object_states: HashMap::new(),
            player_emotion: None,
            has_active_npc_fx: false,
            has_autonomous_npcs: false,
            has_sight_npcs: false,
            has_tile_animations: false,
            mounted_ui: Vec::new(),
            ui_images: OnceCell::new(),
            portraits: HashMap::new(),
            speaker_portraits: HashMap::new(),
            pending_portrait: None,
            overworld_weather: None,
            scripted_weather: None,
            ambient_tint: None,
            scripted_ambient_tint: None,
            link_room: None,
            link_session: None,
            flags: Rc::default(),
            vars: HashMap::new(),
            default_party_ids,
            default_inventory,
            empty_vars,
            play_time_base_secs: 0,
            active_save_slot: 0,
            lang,
            mode: Mode::Idle,
            transition: None,
            pending_scenes: Vec::new(),
            opening_dispatch_pending: false,
            active_scene: None,
            active_storyline: None,
            active_storyline_failed: false,
            completed_storylines: std::collections::BTreeSet::new(),
            last_text: String::new(),
            flash: 0,
            frame_count: 0,
            #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
            watcher,
            #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
            watch_pending: HashSet::new(),
            #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
            watch_cooldown: 0,
            audio,
            save_path,
            write_saves: opts.write_saves,
            external_saves: opts.external_saves,
            external_save: None,
            external_save_present: false,
            rng_script: opts.rng_script.clone(),
            rng_seed: opts.rng_seed,
            battle_count: 0,
            party_state: None,
            party_roster: None,
            inventory: None,
            money: start_money,
            joy_ignore: 0,
            pending_whiteout: false,
            heal_point: None,
            pending_weather: None,
            overworld_rng: None,
            steps_taken: 0,
        };

        if let Some(seed) = &seed {
            Rc::make_mut(&mut game.flags).extend(seed.flags.clone());
            game.vars.extend(seed.vars.clone());
            game.completed_storylines
                .extend(seed.completed_storylines.clone());
        }

        // Optional boot Title Screen (`game.titleScreen: true`), unless an
        // explicit `--map` override or pre-boot seed state was requested.
        let want_title = game
            .project
            .manifest()
            .game
            .as_ref()
            .is_some_and(|g| g.title_screen)
            && opts.map.is_none()
            && seed.is_none();
        if want_title {
            game.open_title_screen(opts.fresh);
            return Ok(game);
        }

        // Resume from a valid save unless `--fresh`, `--map`, or `seed` says
        // otherwise. A corrupt/incompatible save logs and falls through to
        // the normal boot. Disk saves are native-only; the WASM shell
        // restores its localStorage save via `import_save` after boot.
        #[cfg(not(target_arch = "wasm32"))]
        if seed.is_none() && !opts.external_saves && !opts.fresh && opts.map.is_none() {
            if let Some(save) = GameSave::load(&game.save_path) {
                if game.resume_from(save) {
                    return Ok(game);
                }
            }
        }

        let map_ids = game.project.map_ids();
        if map_ids.is_empty() {
            if let Some((px, py)) = seed.as_ref().and_then(|s| s.player_pos) {
                anyhow::bail!(
                    "starting player position ({px}, {py}) cannot be used on a project with no maps"
                );
            }
            // Dialogue-only boot: run the entry scene's `main` to completion.
            let scene = game.project.entry_scene_name()?.to_string();
            log::info!("dotzuki-runner: no maps; booting dialogue-only scene '{scene}'");
            if !game.activate(&scene, "main") {
                log::warn!("entry scene '{scene}' has no playable 'main' storyline");
            }
            return Ok(game);
        }

        let map_id = match &opts.map {
            Some(id) => id.clone(),
            None => game.project.entry_map()?,
        };
        game.boot_map(&map_id)
            .with_context(|| format!("failed to load entry map '{map_id}'"))?;
        if let Some((px, py)) = seed.as_ref().and_then(|s| s.player_pos) {
            if let Some(map) = &game.map {
                let (w, h) = (i32::from(map.width()), i32::from(map.height()));
                if px < 0 || py < 0 || px >= w || py >= h {
                    anyhow::bail!(
                        "starting player position ({px}, {py}) is outside map '{map_id}' bounds ({w}x{h})"
                    );
                }
            }
            game.debug_place(px, py, Direction::Down);
        }
        game.mode = Mode::Overworld;
        game.dispatch_opening();
        Ok(game)
    }

    fn install_map(&mut self, map: RuntimeMap) {
        if let Some(track) = map.music().filter(|t| self.audio.has_track(t)) {
            self.audio.play_music(track);
        } else {
            self.audio.stop_music();
        }
        self.install_map_state(map);
    }

    fn install_map_state(&mut self, map: RuntimeMap) {
        self.cancel_active_approach();
        self.overworld_weather = normalize_overworld_weather(map.objects().weather.as_deref())
            .or_else(|| self.scripted_weather.clone());
        self.ambient_tint = map
            .objects()
            .ambient_tint
            .as_deref()
            .and_then(parse_ambient_tint_str)
            .or(self.scripted_ambient_tint);
        self.npc_sprites.clear();
        for npc in &map.objects().npcs {
            if !npc.sprite.is_empty() && !self.npc_sprites.contains_key(&npc.sprite) {
                if let Some(sheet) = load_walk_sheet(&self.project, &npc.sprite) {
                    self.npc_sprites.insert(npc.sprite.clone(), sheet);
                }
            }
        }
        self.npc_states = Self::init_npc_states(&map);
        self.player_emotion = None;
        self.has_active_npc_fx = false;
        self.has_autonomous_npcs = map.objects().npcs.iter().any(|n| {
            let m = n.movement.trim();
            !m.is_empty() && !m.eq_ignore_ascii_case("still")
        });
        self.has_sight_npcs = map.objects().npcs.iter().any(|n| n.sight_range > 0);
        self.has_tile_animations = map.has_animations();
        self.map = Some(map);
    }

    /// Stop any lingering title/previous-session music when entering a
    /// destination that defines no playable background music track of its own.
    pub(crate) fn stop_music_if_unscored(&mut self, dest_map: Option<&RuntimeMap>) {
        let has_dest_bgm = dest_map
            .and_then(|m| m.music())
            .is_some_and(|track| self.audio.has_track(track));
        if !has_dest_bgm {
            self.audio.stop_music();
        }
    }

    /// Load `map_id` as the first map, spawning at its centre.
    fn boot_map(&mut self, map_id: &str) -> Result<()> {
        let map = self.project.load_map(map_id)?;
        self.install_boot_map(map);
        Ok(())
    }

    /// Install an already-validated [`RuntimeMap`] as the booted entry map.
    pub(crate) fn install_boot_map(&mut self, map: RuntimeMap) {
        let map_id = map.id().to_string();
        self.stop_music_if_unscored(Some(&map));
        let spawn = find_spawn_with_states(&map, &self.object_states);
        let tile = map.tile_size().0 as i32;
        self.camera.clamp_to_bounds(Rect::new(
            0.0,
            0.0,
            map.pixel_width() as f32,
            map.pixel_height() as f32,
        ));
        self.actor = OverworldActor::new(spawn.0, spawn.1, tile);
        self.retained.invalidate();
        self.install_map(map);
        self.center_camera();
        self.camera.update(0.0);
        log::info!("loaded map {map_id} @ ({},{})", spawn.0, spawn.1);
    }

    /// Switch to another map, placing the player at `spawn` facing `facing`.
    /// Returns `false` (leaving the current map untouched) when the
    /// destination can't be loaded, so a bad warp aborts gracefully.
    #[must_use]
    fn enter_map(&mut self, map_id: &str, spawn: (i32, i32), facing: Direction) -> bool {
        self.cancel_navigation();
        let map = match self.project.load_map(map_id) {
            Ok(m) => m,
            Err(e) => {
                log::error!("warp to {map_id} aborted: {e:#}");
                return false;
            }
        };
        self.place_on_map(map, spawn, facing, 0);
        true
    }

    fn place_on_map(&mut self, map: RuntimeMap, spawn: (i32, i32), facing: Direction, level: u8) {
        let npc_occupied = map.objects().npcs.iter().any(|n| {
            Self::npc_visible_in(map.id(), n, &self.object_states) && (n.x, n.y) == spawn
        });
        let (spawn, level) = if map.is_blocked_at(level, spawn.0, spawn.1) || npc_occupied {
            let fallback = find_spawn_with_states(&map, &self.object_states);
            log::warn!(
                "map {}: tile {spawn:?} on level {level} is blocked, using {fallback:?}",
                map.id()
            );
            (fallback, 0)
        } else {
            (spawn, level)
        };
        let tile = map.tile_size().0 as i32;
        self.camera.clamp_to_bounds(Rect::new(
            0.0,
            0.0,
            map.pixel_width() as f32,
            map.pixel_height() as f32,
        ));
        log::info!("loaded map {} @ {spawn:?} on level {level}", map.id());
        self.retained.invalidate();
        self.install_map(map);
        let mut actor = OverworldActor::new(spawn.0, spawn.1, tile);
        actor.place(spawn.0, spawn.1, facing);
        actor.set_elevation(level);
        self.actor = actor;
        self.center_camera();
        self.camera.update(0.0);
    }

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

    // ── scene dispatch ──────────────────────────────────────────────────────

    /// Fire the current map's opening scene(s): eligible `on_enter` routes
    /// first (ordered by descending `priority`, ties broken by compilation
    /// order, re-evaluating `after` prerequisites as earlier queued routes
    /// finish), then `<SceneName>OnLoad`, then a once-only `main`.
    fn dispatch_opening(&mut self) {
        let Some(map) = &self.map else {
            return;
        };
        let map_id = map.id().to_string();

        let mut on_enters: Vec<PendingOnEnter> = self
            .project
            .routes()
            .iter()
            .enumerate()
            .filter(|(_, r)| r.map == map_id && r.on_enter)
            .filter_map(|(idx, r)| {
                self.resolve_route_scene(&map_id, r)
                    .map(|scene| PendingOnEnter {
                        order: idx,
                        priority: r.priority.unwrap_or(0),
                        depth: 0,
                        after: r.after.clone(),
                        scene,
                        storyline: r.storyline.clone(),
                    })
            })
            .collect();
        if !on_enters.is_empty() {
            if on_enters.len() > 1 && on_enters.iter().any(|p| p.after.is_some()) {
                let mut depth_resolver = self.after_depth_resolver();
                for p in &mut on_enters {
                    if p.after.is_some() {
                        p.depth = depth_resolver.depth_for(&p.scene, p.order);
                    }
                }
            }
            on_enters.sort_by(|a, b| {
                b.priority
                    .cmp(&a.priority)
                    .then_with(|| b.depth.cmp(&a.depth))
                    .then_with(|| a.order.cmp(&b.order))
            });
            self.pending_scenes.extend(on_enters);
            if self.pop_pending_scene() {
                return;
            }
        }

        let Some(scene) = self.scene_for_map(&map_id) else {
            return;
        };
        let onload = format!("{scene}OnLoad");
        if scene_has_onload(&self.project, &scene) {
            self.activate_exact(&scene, &onload);
            return;
        }
        let played_flag = format!("__played_main_{map_id}");
        if !self.storyline_has_explicit_route(&map_id, &scene, "main")
            && !self.flags.get(&played_flag).copied().unwrap_or(false)
            && scene_has_fn(&self.project, &scene, "main")
        {
            // Set before playing so a failing scene can't retrigger every entry.
            Rc::make_mut(&mut self.flags).insert(played_flag, true);
            self.activate(&scene, "main");
        }
    }

    /// Resolve the original declaring scene of `(scene, storyline)` across
    /// `@import` inheritance so trigger gates attached to the declaring scene's
    /// storyline remain enforced on importing scenes.
    fn declaring_scene_for<'a>(&'a self, scene: &'a str, storyline: &str) -> &'a str {
        let pairs = &self.project.report().imported_storylines;
        pairs
            .binary_search_by(|(imp, st, _)| {
                imp.as_str()
                    .cmp(scene)
                    .then_with(|| st.as_str().cmp(storyline))
            })
            .ok()
            .map_or(scene, |idx| pairs[idx].2.as_str())
    }

    /// True when `(scene, storyline)` (or the original scene it was `@import`ed
    /// from) carries an explicit `@trigger(...)` route, meaning its activation
    /// is governed by trigger matching (`map`, `on_enter`, `npc`, `coords`,
    /// `after`, `priority`) rather than an unconditional implicit fallback.
    fn storyline_has_explicit_route(&self, map_id: &str, scene: &str, storyline: &str) -> bool {
        let owner = self.declaring_scene_for(scene, storyline);
        self.project.routes().iter().any(|r| {
            r.storyline == storyline
                && self
                    .resolve_route_scene(map_id, r)
                    .is_some_and(|resolved| resolved == owner)
        })
    }

    /// The compiled scene belonging to a map: the scene whose source file is
    /// `<maps_dir>/<map>/script.scene`, else a scene named like the map.
    fn scene_for_map(&self, map_id: &str) -> Option<String> {
        for (name, _js, source_path) in &self.project.report().scenes {
            let path = Path::new(source_path);
            if path.file_stem().is_some_and(|s| s == "script")
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|d| d == map_id)
            {
                return Some(name.clone());
            }
        }
        if self.project.stem_for_scene_name(map_id).is_some() {
            return Some(map_id.to_string());
        }
        None
    }

    /// Resolve the owning scene for a compiled [`RouteEntry`]: prefers the
    /// exact scene that declared the `@trigger(...)` route, falling back to
    /// [`scene_with_storyline`](Self::scene_with_storyline) only for synthetic
    /// routes that carry no `scene` field.
    fn resolve_route_scene(
        &self,
        map_id: &str,
        route: &dotzuki_engine_dsl::compiler::RouteEntry,
    ) -> Option<String> {
        if let Some(ref declared) = route.scene {
            if scene_has_fn(&self.project, declared, &route.storyline) {
                return Some(declared.clone());
            }
        }
        self.scene_with_storyline(map_id, &route.storyline)
    }

    /// The scene exporting a storyline: the current map's scene first, then
    /// any compiled scene (matched on the generated export names).
    fn scene_with_storyline(&self, map_id: &str, storyline: &str) -> Option<String> {
        self.resolve_storyline_target(map_id, storyline)
            .map(|(scene, _)| scene)
    }

    /// Resolve a storyline reference (`"help"` or generated export name
    /// `"storyline_help"`) to `(owning_scene, authored_storyline_name)`.
    /// Always checks an explicitly declared `@storyline("<candidate>")` first
    /// (`storyline_<candidate>`) before stripping a leading `"storyline_"`
    /// prefix, preserving the distinction when both `@storyline("help")` and
    /// `@storyline("storyline_help")` exist in the project.
    fn resolve_storyline_target(&self, map_id: &str, candidate: &str) -> Option<(String, String)> {
        let find_authored = |authored: &str| -> Option<String> {
            if let Some(scene) = self.scene_for_map(map_id) {
                if scene_has_authored_storyline(&self.project, &scene, authored) {
                    return Some(scene);
                }
            }
            self.project
                .report()
                .scenes
                .iter()
                .map(|(name, _, _)| name)
                .find(|name| scene_has_authored_storyline(&self.project, name, authored))
                .cloned()
        };
        if let Some(scene) = find_authored(candidate) {
            return Some((scene, candidate.to_string()));
        }
        if let Some(stripped) = candidate.strip_prefix("storyline_") {
            if let Some(scene) = find_authored(stripped) {
                return Some((scene, stripped.to_string()));
            }
        }
        None
    }

    /// Verify that a dialogue-only project's entry scene and `main` storyline
    /// can be started cleanly before clearing any existing save on New Game.
    pub(crate) fn preflight_dialogue_new_game(&self, start_money: u32) -> Result<(), String> {
        let scene = self.project.entry_scene_name().map_err(|e| {
            log::error!("title New Game failed to resolve entry scene: {e:#}");
            format!("{e:#}")
        })?;
        let empty_flags = Rc::default();
        let query = SceneQueryState {
            money: start_money,
            inventory: Rc::clone(&self.default_inventory),
            party_ids: Rc::clone(&self.default_party_ids),
            vars: Rc::clone(&self.empty_vars),
            link_connected: self.link_room.is_some(),
        };
        let (vm, _cmd) = SceneVm::start_with_state(
            &self.project,
            scene,
            "main",
            &empty_flags,
            &self.lang,
            (0, 0),
            query,
        )
        .map_err(|e| {
            log::error!("title New Game failed to start {scene}::main: {e}");
            e
        })?;
        if vm.had_error() {
            let msg = format!("{scene}::main rejected during startup");
            log::error!("title New Game failed to start {scene}::main: {msg}");
            return Err(msg);
        }
        Ok(())
    }

    /// Activate a fresh scene with the current flags, language, player tile,
    /// and live inventory/money/party query state.
    fn activate(&mut self, scene: &str, storyline: &str) -> bool {
        self.activate_inner(scene, storyline, false)
    }

    /// Activate an exact top-level export (such as `<Scene>OnLoad`) without
    /// aliasing a `@storyline("<Scene>OnLoad")` export.
    fn activate_exact(&mut self, scene: &str, export_name: &str) -> bool {
        self.activate_inner(scene, export_name, true)
    }

    fn activate_inner(&mut self, scene: &str, storyline: &str, exact_export: bool) -> bool {
        self.pending_portrait = None;
        let (x, y) = self.actor.tile();
        let position = (x.clamp(0, 255) as u8, y.clamp(0, 255) as u8);
        let query = SceneQueryState {
            money: self.money,
            inventory: match &self.inventory {
                Some(inv) => Rc::new(inv.clone()),
                None => Rc::clone(&self.default_inventory),
            },
            party_ids: match &self.party_roster {
                Some(roster) => Rc::new(roster.clone()),
                None => Rc::clone(&self.default_party_ids),
            },
            vars: if self.vars.is_empty() {
                Rc::clone(&self.empty_vars)
            } else {
                Rc::new(self.vars.clone())
            },
            link_connected: self.link_room.is_some(),
        };
        let started = if exact_export {
            SceneVm::start_exact_with_state(
                &self.project,
                scene,
                storyline,
                &self.flags,
                &self.lang,
                position,
                query,
            )
        } else {
            let export_fn = if scene_has_authored_storyline(&self.project, scene, storyline) {
                format!("storyline_{storyline}")
            } else {
                storyline.to_string()
            };
            SceneVm::start_with_state(
                &self.project,
                scene,
                &export_fn,
                &self.flags,
                &self.lang,
                position,
                query,
            )
        };
        match started {
            Ok((engine, cmd)) if !engine.had_error() => {
                log::info!("activate {scene}::{storyline}");
                self.active_scene = Some(scene.to_owned());
                self.active_storyline = (!exact_export).then(|| storyline.to_owned());
                self.active_storyline_failed = false;
                self.pump(engine, cmd, true);
                true
            }
            Ok(_) => {
                log::warn!("run {scene}::{storyline}: rejected during startup");
                self.active_storyline = None;
                self.active_storyline_failed = false;
                false
            }
            Err(err) => {
                log::warn!("run {scene}::{storyline}: {err}");
                self.active_storyline = None;
                self.active_storyline_failed = false;
                false
            }
        }
    }

    /// Check whether a route's optional `after` prerequisite is satisfied:
    /// true when no `after` is set, when the named storyline has completed, or
    /// when a persistent story flag of that name is set.
    pub(crate) fn is_after_satisfied(&self, after: Option<&str>) -> bool {
        after.is_none_or(|prereq| self.completed_storylines.contains(prereq) || self.flag(prereq))
    }

    /// Build a per-dispatch memoized resolver for context-aware `after`-chain
    /// depths across compiled storyline routes.
    fn after_depth_resolver(&self) -> AfterDepthResolver<'_> {
        AfterDepthResolver::new(self)
    }

    /// Pop the next highest-priority eligible `on_enter` storyline (whose
    /// optional `after` storyline/flag prerequisite is currently satisfied,
    /// re-evaluating context-aware `after`-chain depth dynamically against
    /// live state) and activate it. Clears remaining unsatisfied entries and
    /// returns `false` once none can fire.
    fn pop_pending_scene(&mut self) -> bool {
        while !self.pending_scenes.is_empty() {
            let best_pos = {
                let mut depth_resolver: Option<AfterDepthResolver<'_>> = None;
                let mut best: Option<(usize, i32, usize, usize, bool)> = None;
                for (pos, p) in self.pending_scenes.iter().enumerate() {
                    if !self.is_after_satisfied(p.after.as_deref()) {
                        continue;
                    }
                    let has_after = p.after.is_some();
                    match best {
                        None => best = Some((pos, p.priority, 0, p.order, false)),
                        Some((_, bp, _, _, _)) if p.priority > bp => {
                            best = Some((pos, p.priority, 0, p.order, false));
                        }
                        Some((_, bp, _, _, _)) if p.priority < bp => {}
                        Some((bpos, bp, mut bd, bo, b_computed)) => {
                            if !b_computed {
                                let bp_entry = &self.pending_scenes[bpos];
                                bd = if bp_entry.after.is_some() {
                                    depth_resolver
                                        .get_or_insert_with(|| self.after_depth_resolver())
                                        .depth_for(&bp_entry.scene, bp_entry.order)
                                } else {
                                    0
                                };
                            }
                            let d = if has_after {
                                depth_resolver
                                    .get_or_insert_with(|| self.after_depth_resolver())
                                    .depth_for(&p.scene, p.order)
                            } else {
                                0
                            };
                            if (p.priority, d, std::cmp::Reverse(p.order))
                                > (bp, bd, std::cmp::Reverse(bo))
                            {
                                best = Some((pos, p.priority, d, p.order, true));
                            } else {
                                best = Some((bpos, bp, bd, bo, true));
                            }
                        }
                    }
                }
                best.map(|(pos, _, _, _, _)| pos)
            };
            let Some(pos) = best_pos else {
                break;
            };
            let next = self.pending_scenes.remove(pos);
            if self.activate(&next.scene, &next.storyline) {
                return true;
            }
        }
        self.pending_scenes.clear();
        false
    }

    /// The scene VM: drive the command stream from `cmd` onward, owning
    /// `engine`. Suspends (storing the engine in [`Mode`]) on commands that
    /// need UI or time; transparently resolves side-effect commands; ends the
    /// scene on stream end or error. `first` marks the initial command of a
    /// fresh activation — an immediate `None` there means the scene produced
    /// nothing at all (typically an unregistered `game.*` call killed it).
    fn pump(&mut self, mut engine: SceneVm, mut cmd: Option<ScriptCommand>, first: bool) {
        let scene = self.active_scene.clone().unwrap_or_default();
        let mut first = first;
        loop {
            match cmd {
                Some(ScriptCommand::ShowText { text }) => {
                    let armed = self.pending_portrait.take();
                    let inline = engine.take_portrait();
                    let explicit = match inline {
                        Some(p) => (!p.trim().is_empty()).then_some(p),
                        None => armed,
                    };
                    let portrait = self.resolve_dialogue_portrait(explicit, &text);
                    self.last_text = text.clone();
                    let pages = paginate_for(&text, self.screen_w, portrait.is_some());
                    self.mode = Mode::Text(TextState {
                        engine: Some(engine),
                        pages,
                        portrait,
                    });
                    return;
                }
                Some(ScriptCommand::ShowChoice { options }) => {
                    self.mode = Mode::Choice(ChoiceState {
                        engine,
                        options,
                        cursor: 0,
                        context_text: self.last_text.clone(),
                    });
                    return;
                }
                Some(ScriptCommand::Delay { frames }) => {
                    self.mode = Mode::Delay(DelayState {
                        engine,
                        frames_left: frames,
                        service: None,
                    });
                    return;
                }
                Some(ScriptCommand::WarpTo { map, x, y }) => {
                    log::info!("scene warp → {map} ({x},{y})");
                    // On a bad dest, enter_map logs and leaves us put; resume
                    // the scene regardless so it can't deadlock on the warp.
                    if self.enter_map(&map, (x as i32, y as i32), Direction::Down) {
                        self.pending_scenes.clear();
                        self.opening_dispatch_pending = true;
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::FadeScreen { fade_type }) => {
                    log::info!("fadeScreen({fade_type}) (cosmetic in dotzuki run v1)");
                    self.flash = FLASH_FRAMES;
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::SetFlag { flag }) => {
                    engine.set_flag(&flag, true);
                    Rc::make_mut(&mut self.flags).insert(flag, true);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::ResetFlag { flag }) => {
                    engine.set_flag(&flag, false);
                    Rc::make_mut(&mut self.flags).insert(flag, false);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::CheckFlag { flag }) => {
                    let value = self.flags.get(&flag).copied().unwrap_or(false);
                    cmd = self.signal(&mut engine, CommandResult::Bool(value));
                }
                Some(ScriptCommand::PlayMusic { music_id }) => {
                    self.audio.play_music(&music_id);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::PlaySound { sound_id }) => {
                    self.audio.play_sound(&sound_id);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::StopMusic) => {
                    self.audio.stop_music();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::FadeOutMusic) => {
                    self.audio.fade_out_music();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::StartBattle { trainer_id }) => {
                    log::info!("scene → battle: startBattle({trainer_id})");
                    match self.build_battle(&trainer_id) {
                        Some(battle) => {
                            let pushed = self.enter_battle_bgm(&battle);
                            self.mode = Mode::Battle(Box::new(BattleState {
                                engine: Some(engine),
                                battle,
                                battle_bgm_pushed: pushed,
                                victory_music_played: false,
                            }));
                            return;
                        }
                        None => {
                            cmd = self.signal(&mut engine, CommandResult::Text("win".to_string()));
                        }
                    }
                }
                Some(ScriptCommand::StartWildBattle { species, level }) => {
                    log::info!("scene → battle: startWildBattle({species}, lv{level})");
                    match self.build_wild_battle(&species, level) {
                        Some(battle) => {
                            let pushed = self.enter_battle_bgm(&battle);
                            self.mode = Mode::Battle(Box::new(BattleState {
                                engine: Some(engine),
                                battle,
                                battle_bgm_pushed: pushed,
                                victory_music_played: false,
                            }));
                            return;
                        }
                        None => {
                            cmd = self.signal(&mut engine, CommandResult::Text("win".to_string()));
                        }
                    }
                }
                Some(ScriptCommand::Heal) => {
                    self.heal_party_to_full();
                    if let Some(map) = self.current_map_id() {
                        self.heal_point = Some(HealPoint {
                            map: map.to_owned(),
                            player: self.player_location(),
                        });
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::SetWeather { weather }) => {
                    log::info!("scene → weather: {weather:?}");
                    let norm = normalize_overworld_weather(weather.as_deref());
                    self.scripted_weather = norm.clone();
                    self.overworld_weather = norm.or_else(|| {
                        self.map.as_ref().and_then(|m| {
                            normalize_overworld_weather(m.objects().weather.as_deref())
                        })
                    });
                    // Keep battle-armed weather tied strictly to the explicit
                    // script command (`clearWeather()` -> `weather == None` ->
                    // cancels `pending_weather` even if the map still displays
                    // declarative visual overworld weather).
                    self.pending_weather = weather
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    self.retained.invalidate();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::OpenShop { items }) => {
                    log::info!("scene → shop: openShop({items:?})");
                    // Suspend the scene; Mode::Shop resumes it with Void on
                    // exit. Buy + Sell (see game::menu).
                    let items = self.build_shop_items(&items);
                    self.mode = Mode::Shop(Box::new(ShopState::new(engine, items)));
                    return;
                }
                Some(ScriptCommand::GiveItem { item_id, quantity }) => {
                    self.ensure_inventory();
                    let inv = self.inventory.get_or_insert_with(HashMap::new);
                    let entry = inv.entry(item_id.clone()).or_insert(0);
                    *entry = entry.saturating_add(u32::from(quantity));
                    let count = *entry;
                    engine.set_item_count(&item_id, count);
                    cmd = self.signal(&mut engine, CommandResult::Bool(true));
                }
                Some(ScriptCommand::TakeItem { item_id, quantity }) => {
                    self.ensure_inventory();
                    let need = u32::from(quantity);
                    let inv = self.inventory.get_or_insert_with(HashMap::new);
                    let have = inv.get(&item_id).copied().unwrap_or(0);
                    let taken = if have >= need {
                        let left = have - need;
                        if left == 0 {
                            inv.remove(&item_id);
                        } else {
                            inv.insert(item_id.clone(), left);
                        }
                        engine.set_item_count(&item_id, left);
                        true
                    } else {
                        false
                    };
                    cmd = self.signal(&mut engine, CommandResult::Bool(taken));
                }
                Some(ScriptCommand::GiveMoney { amount }) => {
                    self.money = self.money.saturating_add(amount);
                    engine.set_money(self.money);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::TakeMoney { amount }) => {
                    let ok = if self.money >= amount {
                        self.money -= amount;
                        engine.set_money(self.money);
                        true
                    } else {
                        false
                    };
                    cmd = self.signal(&mut engine, CommandResult::Bool(ok));
                }
                Some(ScriptCommand::GiveMonster { species, level }) => {
                    let added = self.join_party(&species, level);
                    engine.set_party(&self.active_party_ids());
                    cmd = self.signal(&mut engine, CommandResult::Bool(added));
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "device" => {
                    // A boot scene can run before the window attaches. Give the
                    // host until the next update to advertise its capabilities.
                    let action = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned();
                    self.mode = Mode::Delay(DelayState {
                        engine,
                        frames_left: 0,
                        service: Some(ServiceWait::Request(action)),
                    });
                    return;
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "leaveParty" => {
                    let id = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let removed = self.leave_party(&id);
                    engine.set_party(&self.active_party_ids());
                    cmd = self.signal(&mut engine, CommandResult::Bool(removed));
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "setVar" => {
                    let key = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !key.is_empty() {
                        let val = match args.get(1) {
                            Some(serde_json::Value::Number(n)) => {
                                SaveVar::Number(n.as_f64().unwrap_or(0.0))
                            }
                            Some(serde_json::Value::String(s)) => SaveVar::Text(s.clone()),
                            Some(serde_json::Value::Bool(b)) => {
                                SaveVar::Number(if *b { 1.0 } else { 0.0 })
                            }
                            _ => SaveVar::Text(String::new()),
                        };
                        engine.set_var(&key, &val);
                        self.vars.insert(key, val);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "addVar" => {
                    let key = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let delta = args.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0);
                    let next = self
                        .vars
                        .get(&key)
                        .and_then(SaveVar::as_number)
                        .unwrap_or(0.0)
                        + delta;
                    if !key.is_empty() {
                        let val = SaveVar::Number(next);
                        engine.set_var(&key, &val);
                        self.vars.insert(key, val);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Number(next));
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "equipItem" => {
                    let member_id = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let item_id = args
                        .get(1)
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let ok = self.equip_item(&member_id, &item_id);
                    if ok {
                        let left = self
                            .inventory
                            .as_ref()
                            .and_then(|i| i.get(&item_id))
                            .copied()
                            .unwrap_or(0);
                        engine.set_item_count(&item_id, left);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Bool(ok));
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "unequipSlot" => {
                    let member_id = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let slot = args
                        .get(1)
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let removed = self.unequip_slot(&member_id, &slot);
                    if let Some(ref item_id) = removed {
                        let count = self
                            .inventory
                            .as_ref()
                            .and_then(|i| i.get(item_id))
                            .copied()
                            .unwrap_or(0);
                        engine.set_item_count(item_id, count);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Bool(removed.is_some()));
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "openLinkRoom" => {
                    let room = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or("default")
                        .to_string();
                    self.link_room = Some(room.clone());
                    let party_ids = self.active_party_ids();
                    if let Some(session) = &mut self.link_session {
                        let _ = session.send(crate::link::RunnerLinkMessage::Hello {
                            room,
                            player_name: self.project.manifest().name.clone(),
                            party_ids,
                        });
                    }
                    engine.set_link_connected(true);
                    cmd = self.signal(&mut engine, CommandResult::Bool(true));
                }
                Some(ScriptCommand::Custom { ref name, .. }) if name == "closeLinkRoom" => {
                    self.link_room = None;
                    self.link_session = None;
                    engine.set_link_connected(false);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "delVar" => {
                    let key = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !key.is_empty() {
                        self.vars.remove(&key);
                        engine.del_var(&key);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "setPortrait" => {
                    let p = args
                        .first()
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    self.pending_portrait = (!p.is_empty()).then_some(p);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "setMusicVolume" => {
                    if let Some(v) = args.first().and_then(|x| x.as_f64()) {
                        let vol = if v > 1.0 && v <= 100.0 {
                            (v / 100.0) as f32
                        } else {
                            v as f32
                        };
                        self.audio.set_bgm_volume(vol);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "setSfxVolume" => {
                    if let Some(v) = args.first().and_then(|x| x.as_f64()) {
                        let vol = if v > 1.0 && v <= 100.0 {
                            (v / 100.0) as f32
                        } else {
                            v as f32
                        };
                        self.audio.set_sfx_volume(vol);
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, ref args }) if name == "setAmbientTint" => {
                    let tint = parse_ambient_tint_args(args);
                    self.scripted_ambient_tint = tint;
                    self.ambient_tint = tint.or_else(|| {
                        self.map
                            .as_ref()
                            .and_then(|m| m.objects().ambient_tint.as_deref())
                            .and_then(parse_ambient_tint_str)
                    });
                    self.retained.invalidate();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::Custom { ref name, .. }) if name == "clearAmbientTint" => {
                    self.scripted_ambient_tint = None;
                    self.ambient_tint = self
                        .map
                        .as_ref()
                        .and_then(|m| m.objects().ambient_tint.as_deref())
                        .and_then(parse_ambient_tint_str);
                    self.retained.invalidate();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::ShowObject { object_index }) => {
                    self.set_object_visible_by_index(object_index, true);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::HideObject { object_index }) => {
                    self.set_object_visible_by_index(object_index, false);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::ShowObjectByName { toggle_id }) => {
                    self.set_object_visible_by_name(&toggle_id, true);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::HideObjectByName { toggle_id }) => {
                    self.set_object_visible_by_name(&toggle_id, false);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::FaceNpc { npc_id, direction }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        if let Some(state) = self.npc_states.get_mut(idx) {
                            state.actor.set_facing(parse_facing(&direction));
                            self.retained.invalidate();
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::FacePlayer { direction }) => {
                    self.actor.set_facing(parse_facing(&direction));
                    self.retained.invalidate();
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::SetNpcPosition { npc_id, x, y }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        if let Some(state) = self.npc_states.get_mut(idx) {
                            let facing = state.actor.facing();
                            state.walk_steps.clear();
                            state.actor.place(i32::from(x), i32::from(y), facing);
                            self.retained.invalidate();
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::SetNpcFrame { npc_id, frame }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        if let Some(state) = self.npc_states.get_mut(idx) {
                            state.frame_override = Some(frame);
                            self.retained.invalidate();
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::MovePlayer { path }) => {
                    let steps = waypoint_steps(self.actor.tile(), &path);
                    if steps.is_empty() {
                        cmd = self.signal(&mut engine, CommandResult::Void);
                    } else {
                        self.mode = Mode::Cutscene(Box::new(CutsceneState {
                            engine,
                            kind: CutsceneKind::PlayerWalk { steps },
                        }));
                        return;
                    }
                }
                Some(ScriptCommand::MovePlayerRelative { steps }) => {
                    let queue = relative_delta_steps(&steps);
                    if queue.is_empty() {
                        cmd = self.signal(&mut engine, CommandResult::Void);
                    } else {
                        self.mode = Mode::Cutscene(Box::new(CutsceneState {
                            engine,
                            kind: CutsceneKind::PlayerWalk { steps: queue },
                        }));
                        return;
                    }
                }
                Some(ScriptCommand::MovePlayerTo { x, y }) => {
                    let steps = self.shortest_or_manhattan_steps(
                        self.actor.tile(),
                        (i32::from(x), i32::from(y)),
                        None,
                    );
                    if steps.is_empty() {
                        cmd = self.signal(&mut engine, CommandResult::Void);
                    } else {
                        self.mode = Mode::Cutscene(Box::new(CutsceneState {
                            engine,
                            kind: CutsceneKind::PlayerWalk { steps },
                        }));
                        return;
                    }
                }
                Some(ScriptCommand::MoveNpc { npc_id, path }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        let origin = self
                            .npc_states
                            .get(idx)
                            .map_or((0, 0), |s| s.actor.tile());
                        let steps = waypoint_steps(origin, &path);
                        if !steps.is_empty() {
                            self.queue_npc_steps(idx, steps);
                            self.mode = Mode::Cutscene(Box::new(CutsceneState {
                                engine,
                                kind: CutsceneKind::NpcWalk { npc_index: idx },
                            }));
                            return;
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::StartNpcMove { npc_id, path }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        let origin = self
                            .npc_states
                            .get(idx)
                            .map_or((0, 0), |s| s.actor.tile());
                        let steps = waypoint_steps(origin, &path);
                        if !steps.is_empty() {
                            self.queue_npc_steps(idx, steps);
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::MoveNpcTo { npc_id, x, y }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        let origin = self
                            .npc_states
                            .get(idx)
                            .map_or((0, 0), |s| s.actor.tile());
                        let steps = self.shortest_or_manhattan_steps(
                            origin,
                            (i32::from(x), i32::from(y)),
                            Some(idx),
                        );
                        if !steps.is_empty() {
                            self.queue_npc_steps(idx, steps);
                            self.mode = Mode::Cutscene(Box::new(CutsceneState {
                                engine,
                                kind: CutsceneKind::NpcWalk { npc_index: idx },
                            }));
                            return;
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::StartNpcMoveTo { npc_id, x, y }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        let origin = self
                            .npc_states
                            .get(idx)
                            .map_or((0, 0), |s| s.actor.tile());
                        let steps = self.shortest_or_manhattan_steps(
                            origin,
                            (i32::from(x), i32::from(y)),
                            Some(idx),
                        );
                        if !steps.is_empty() {
                            self.queue_npc_steps(idx, steps);
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::AwaitNpcMove { npc_id }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        if self.npc_states.get(idx).is_some_and(NpcLiveState::is_busy) {
                            self.mode = Mode::Cutscene(Box::new(CutsceneState {
                                engine,
                                kind: CutsceneKind::NpcWalk { npc_index: idx },
                            }));
                            return;
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::FollowNpc {
                    npc_id,
                    target_x,
                    target_y,
                }) => {
                    if let Some(idx) = self.find_npc_index(&npc_id) {
                        let npc_origin = self
                            .npc_states
                            .get(idx)
                            .map_or((0, 0), |s| s.actor.tile());
                        let npc_steps = self.shortest_or_manhattan_steps(
                            npc_origin,
                            (i32::from(target_x), i32::from(target_y)),
                            Some(idx),
                        );
                        let mut player_steps = self.shortest_or_manhattan_steps(
                            self.actor.tile(),
                            npc_origin,
                            Some(idx),
                        );
                        // Trail one tile behind the NPC along its path.
                        for step in npc_steps.iter().take(npc_steps.len().saturating_sub(1)) {
                            player_steps.push_back(*step);
                        }
                        if !npc_steps.is_empty() || !player_steps.is_empty() {
                            self.queue_npc_steps(idx, npc_steps);
                            self.mode = Mode::Cutscene(Box::new(CutsceneState {
                                engine,
                                kind: CutsceneKind::Follow {
                                    npc_index: idx,
                                    player_steps,
                                },
                            }));
                            return;
                        }
                    }
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::ShowEmotionBubble { npc_id, emotion }) => {
                    let is_player = npc_id.is_empty() || npc_id.eq_ignore_ascii_case("player");
                    if is_player {
                        self.player_emotion = Some((emotion, EMOTION_FRAMES));
                        self.has_active_npc_fx = true;
                    } else if let Some(idx) = self.find_npc_index(&npc_id) {
                        if let Some(state) = self.npc_states.get_mut(idx) {
                            state.emotion = Some((emotion, EMOTION_FRAMES));
                            self.has_active_npc_fx = true;
                        }
                    }
                    self.retained.invalidate();
                    self.mode = Mode::Cutscene(Box::new(CutsceneState {
                        engine,
                        kind: CutsceneKind::Emotion {
                            frames_left: EMOTION_FRAMES,
                        },
                    }));
                    return;
                }
                Some(ScriptCommand::ShowScene {
                    scene_name,
                    layout_json,
                }) => {
                    self.show_ui_screen(&scene_name, layout_json.as_deref());
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::HideScene { scene_name }) => {
                    self.hide_ui_screen(&scene_name);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::UpdateUI {
                    scene_name,
                    data_json,
                }) => {
                    self.update_ui_screen(&scene_name, &data_json);
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::SetJoyIgnore { mask }) => {
                    self.joy_ignore = mask;
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(ScriptCommand::ClearJoyIgnore) => {
                    self.joy_ignore = 0;
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                Some(other) => {
                    // An unimplemented command must never deadlock the VM.
                    log::warn!(
                        "unhandled scene command {other:?} in scene '{scene}' — \
                         auto-completing with Void"
                    );
                    cmd = self.signal(&mut engine, CommandResult::Void);
                }
                None => {
                    if first {
                        log::warn!(
                            "scene '{scene}' finished without producing any command — \
                             did it call an unregistered game.* function?"
                        );
                    }
                    self.finish_scene(engine);
                    return;
                }
            }
            first = false;
        }
    }

    /// `signal_done` wrapper translating errors into a stream end.
    fn signal(
        &mut self,
        engine: &mut SceneVm,
        result: CommandResult,
    ) -> Option<ScriptCommand> {
        match engine.signal_done(result) {
            Ok(cmd) => cmd,
            Err(e) => {
                let scene = self.active_scene.clone().unwrap_or_default();
                log::warn!("scene '{scene}' signal failed: {e}");
                self.active_storyline_failed = true;
                None
            }
        }
    }

    /// Build a battle against enemy record `enemy_id`. Returns `None` — the
    /// scene continues with `"win"` (undefeated-continue) — when the project
    /// has no `battle` section; a broken section (unknown table ids, bad
    /// records, unparseable rules) logs a clear error and also yields `None`,
    /// so a misconfigured battle can never deadlock the scene VM.
    fn build_wild_battle(&mut self, species: &str, level: u8) -> Option<Battle> {
        self.build_battle_with_enemy_level(species, (level > 0).then_some(level))
    }

    fn enter_battle_bgm(&mut self, battle: &Battle) -> bool {
        let battle_track = battle
            .encounter_music()
            .map(str::to_string)
            .or_else(|| {
                self.project
                    .manifest()
                    .battle
                    .as_ref()
                    .and_then(|b| b.music.clone())
            })
            .filter(|id| self.audio.has_track(id));
        // If only `victoryMusic` is configured (no battle track), keep the
        // overworld BGM playing during combat and defer `push_bgm_state()`
        // until victory narration actually begins.
        let Some(track) = battle_track else {
            return false;
        };
        self.audio.push_bgm_state();
        self.audio.play_music(&track);
        true
    }

    fn build_battle(&mut self, enemy_id: &str) -> Option<Battle> {
        self.build_battle_with_enemy_level(enemy_id, None)
    }

    fn build_battle_with_enemy_level(
        &mut self,
        enemy_id: &str,
        enemy_level: Option<u8>,
    ) -> Option<Battle> {
        if self.project.manifest().battle.is_none() {
            log::warn!(
                "startBattle({enemy_id}): project has no battle section — \
                 auto-completing with \"win\""
            );
            return None;
        }
        let rng: Box<dyn BattleRng> = match (&self.rng_script, self.rng_seed) {
            (Some(bytes), _) => Box::new(ScriptedRng::new(bytes.clone())),
            (None, Some(base_seed)) => {
                let idx = self.battle_count;
                self.battle_count = self.battle_count.wrapping_add(1);
                let derived = splitmix64_seed(base_seed ^ idx.wrapping_mul(0xD1B5_4A32_D192_ED03));
                Box::new(XorshiftRng::seed(derived))
            }
            (None, None) => {
                // SystemTime::now() panics on wasm32-unknown-unknown; there
                // the seed is pure-Rust entropy from the frame counter.
                #[cfg(not(target_arch = "wasm32"))]
                let seed = {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_nanos() as u64)
                        .unwrap_or(0);
                    nanos ^ self.frame_count
                };
                #[cfg(target_arch = "wasm32")]
                let seed =
                    self.frame_count.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA076_1D64_78BD_642F;
                Box::new(XorshiftRng::seed(seed))
            }
        };
        let roster = self.active_party_roster().map(|r| r.to_vec());
        match BattleSetup::from_project(&self.project).and_then(|setup| {
            setup.start_with_roster_and_levels(
                enemy_id,
                rng,
                self.party_state.as_deref(),
                self.inventory.as_ref(),
                roster.as_deref(),
                None,
                enemy_level,
            )
        }) {
            Ok(mut battle) => {
                battle.set_lang(&self.lang);
                battle.set_currency(self.currency());
                // v2-e: hand the scene-armed weather to the battle (it stays
                // pending until the battle ends — a failed build keeps it for
                // the next startBattle), then run the battle-start hook pass
                // (weather intro + both actives' ability SwitchIn hooks).
                battle.set_weather(self.pending_weather.clone());
                battle.begin();
                Some(battle)
            }
            Err(e) => {
                log::error!("startBattle({enemy_id}): battle setup failed: {e:#}");
                None
            }
        }
    }

    /// End the active scene: harvest flags into the persistent store, return
    /// to the overworld (or idle), then continue with any queued `on_enter`
    /// storyline or a deferred opening dispatch (scene `WarpTo`). A lost
    /// battle's whiteout takes precedence over both — the queued scenes
    /// belong to a map the player is about to leave.
    fn finish_scene(&mut self, engine: SceneVm) {
        let failed =
            std::mem::replace(&mut self.active_storyline_failed, false) || engine.had_error();
        let (changes, completed_subs) = engine.into_completion_state();
        if !changes.is_empty() {
            Rc::make_mut(&mut self.flags).extend(changes);
        }
        for sub in completed_subs {
            self.completed_storylines.insert(sub);
        }
        if let Some(done) = self.active_storyline.take() {
            if !failed {
                self.completed_storylines.insert(done);
            }
        }
        self.active_scene = None;
        self.mode = if self.map.is_some() {
            Mode::Overworld
        } else {
            Mode::Idle
        };
        if self.pending_whiteout {
            self.pending_whiteout = false;
            self.pending_scenes.clear();
            self.opening_dispatch_pending = false;
            self.start_whiteout();
            return;
        }
        if self.pop_pending_scene() {
            return;
        }
        if self.opening_dispatch_pending {
            self.opening_dispatch_pending = false;
            self.dispatch_opening();
        }
        // Scene over and settled (no queued/deferred scene took over): the
        // flags it set are safe to persist.
        if matches!(self.mode, Mode::Overworld | Mode::Idle) {
            self.write_save();
        }
    }

    // ── hot reload (`--watch`) ─────────────────────────────────────────────

    /// Poll the file watcher and apply pending changes as one batch.
    ///
    /// Called at the top of every [`update`](Self::update); a no-op when
    /// watching is off. Batches are debounced by [`WATCH_DEBOUNCE_FRAMES`]
    /// so an editor save burst applies once.
    #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
    pub fn poll_watch(&mut self) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        self.watch_pending.extend(watcher.poll_events());
        if self.watch_cooldown > 0 {
            self.watch_cooldown -= 1;
            return;
        }
        if self.watch_pending.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = self.watch_pending.drain().collect();
        self.watch_cooldown = WATCH_DEBOUNCE_FRAMES;
        self.apply_watch_batch(paths);
    }

    /// No-op without the `watch` feature (and on WASM, where hot reload is
    /// unsupported).
    #[cfg(any(not(feature = "watch"), target_arch = "wasm32"))]
    pub fn poll_watch(&mut self) {}

    /// Classify a batch of changed paths and reload accordingly:
    ///
    /// - any `.scene` → recompile every DSL dir and swap scenes in place;
    /// - a content file under the **current** map dir (`map.tmx.json`,
    ///   `tileset.png`, objects sidecar) → reload that [`RuntimeMap`];
    /// - a changed data-table record invalidates its definition and menu pixels;
    /// - anything else (other maps, gfx) is ignored — it is
    ///   picked up on next map enter / next boot.
    #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
    fn apply_watch_batch(&mut self, paths: Vec<PathBuf>) {
        let maps_root = self.project.maps_dir();
        let map_dir = self
            .map
            .as_ref()
            .map(|m| crate::map::map_dir(&maps_root, m.id()));
        let mut scenes_changed = false;
        let mut map_changed = false;
        let mut any_map_changed = false;
        let mut records_changed = false;
        for path in &paths {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext == "json" {
                if let Ok(relative) = path.strip_prefix(self.project.root()) {
                    if self
                        .project
                        .invalidate_record_file(&relative.to_string_lossy().replace('\\', "/"))
                    {
                        records_changed = true;
                    }
                }
            }
            if matches!(ext, "scene" | "gui" | "theme" | "style") {
                scenes_changed = true;
            } else if map_dir
                .as_ref()
                .is_some_and(|d| path.parent() == Some(d.as_path()))
            {
                map_changed = true;
                any_map_changed = true;
            } else if let Some(parent) = path.parent() {
                if parent.parent() == Some(maps_root.as_path()) {
                    if let Some(other_id) = parent.file_name().and_then(|s| s.to_str()) {
                        self.project.invalidate_map(other_id);
                        any_map_changed = true;
                    }
                }
            }
        }
        if records_changed {
            self.invalidate_menu_record_caches();
        }
        // Clear cached UI images, portraits, and walk sheets so edited PNGs
        // (or walk-sheet JSON metadata under gfx_root) reload cleanly.
        let mut gfx_changed = false;
        let gfx_root = self.project.gfx_root();
        for path in &paths {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext.eq_ignore_ascii_case("png")
                || (ext.eq_ignore_ascii_case("json")
                    && gfx_root.is_some_and(|gfx| path.starts_with(gfx)))
            {
                gfx_changed = true;
            }
        }
        if gfx_changed {
            self.reload_cached_gfx();
        }
        if scenes_changed {
            self.reload_scenes();
        }
        if map_changed {
            self.reload_current_map();
        } else if any_map_changed {
            self.refresh_open_save_slots_cache();
        }
    }

    /// Clear cached UI images, portraits, title background, player walk sheet,
    /// and current-map NPC walk sheets so edited PNGs reload cleanly without
    /// resetting live NPC positions, immediately re-resolving any portrait
    /// currently displayed by `Mode::Text` (falling back to the previously
    /// decoded sprite if a concurrent file write is temporarily unreadable).
    pub fn reload_cached_gfx(&mut self) {
        self.ui_images = OnceCell::new();
        let prev_portraits = std::mem::take(&mut self.portraits);
        self.speaker_portraits.clear();
        if let Mode::Text(state) = &self.mode {
            if let Some(key) = state.portrait.as_deref() {
                if let Some(reloaded) = self.load_portrait_png(key) {
                    self.portraits.insert(key.to_string(), Some(reloaded));
                } else if let Some(Some(existing)) = prev_portraits.get(key) {
                    self.portraits
                        .insert(key.to_string(), Some(existing.clone()));
                }
            }
        }
        if matches!(self.mode, Mode::Title(_)) {
            let reloaded_bg = self.load_title_bg();
            if let Mode::Title(state) = &mut self.mode {
                state.bg = reloaded_bg;
            }
        }
        self.player_sprite = load_walk_sheet(&self.project, "overworld/player/sheet.png");
        self.npc_sprites.clear();
        if let Some(map) = &self.map {
            for npc in &map.objects().npcs {
                if !npc.sprite.is_empty() && !self.npc_sprites.contains_key(&npc.sprite) {
                    if let Some(sheet) = load_walk_sheet(&self.project, &npc.sprite) {
                        self.npc_sprites.insert(npc.sprite.clone(), sheet);
                    }
                }
            }
        }
        self.retained.invalidate();
        if self.panel.is_some() {
            self.refresh_panel(false);
        }
    }

    /// Recompile the project's DSL and swap the compiled scenes in place.
    /// A scene mid-activation keeps running its old engine; the next
    /// activation (talk/enter) picks up the new source. On a compiler
    /// diagnostic the old scenes keep running (`false`).
    pub fn reload_scenes(&mut self) -> bool {
        match self.project.recompile_scripts() {
            Ok(()) => {
                self.ui_images = OnceCell::new();
                self.refresh_mounted_ui_layouts();
                self.retained.invalidate();
                self.invalidate_overlay();
                log::info!("hot-reload: scenes recompiled");
                true
            }
            Err(e) => {
                log::warn!("hot-reload: scene reload failed, keeping old scenes: {e:#}");
                false
            }
        }
    }

    /// Reload the current map from disk in place, preserving the player's
    /// pixel position, story flags, and any active battle/victory music. On a
    /// load error the old map is kept (`false`); `false` also when there is no
    /// current map.
    pub fn reload_current_map(&mut self) -> bool {
        self.cancel_pointer_input();
        let Some(map) = &self.map else {
            return false;
        };
        let map_id = map.id().to_string();
        let old_map_track = map
            .music()
            .filter(|t| self.audio.has_track(t))
            .map(str::to_string);
        self.project.invalidate_map(&map_id);
        match self.project.load_map(&map_id) {
            Ok(new_map) => {
                let new_map_track = new_map
                    .music()
                    .filter(|t| self.audio.has_track(t))
                    .map(str::to_string);
                self.camera.clamp_to_bounds(Rect::new(
                    0.0,
                    0.0,
                    new_map.pixel_width() as f32,
                    new_map.pixel_height() as f32,
                ));
                self.retained.invalidate();
                self.install_map_state(new_map);
                if new_map_track != old_map_track {
                    if matches!(&self.mode, Mode::Battle(s) if s.battle_bgm_pushed) {
                        self.audio.replace_top_suspended_bgm(new_map_track);
                    } else if let Some(track) = &new_map_track {
                        self.audio.play_music(track);
                    } else {
                        self.audio.stop_music();
                    }
                }
                self.center_camera();
                self.camera.update(0.0);
                self.refresh_open_save_slots_cache();
                log::info!("hot-reload: reloaded map '{map_id}'");
                true
            }
            Err(e) => {
                log::warn!("hot-reload: map '{map_id}' reload failed, keeping old map: {e:#}");
                false
            }
        }
    }

    // ── per-frame update ────────────────────────────────────────────────────

    /// Advance the game one frame. Callable without any window (headless
    /// tests, the `run_headless` driver); the `GameLoop` impl forwards here.
    pub fn update(&mut self, input: &InputState) {
        if !self.host.device.active() || self.host.device.editing() {
            return;
        }
        let merged = self.host.needs_input_merge().then(|| self.host.input(input));
        let input = merged.as_ref().unwrap_or(input);
        // Input-only screens can reuse their snapshot while idle. Transitions,
        // cutscenes and whiteouts can open a different screen without input.
        let submitted = self.pending_tap.is_some();
        let refresh = self.panel.is_some()
            && (submitted
                || input.any_just_pressed()
                || self.flash != 0
                || self.transition.is_some()
                || !matches!(self.mode, Mode::Menu(_) | Mode::Shop(_) | Mode::Battle(_)
                    | Mode::Text(_) | Mode::Choice(_)));
        self.update_frame(input);
        if refresh {
            self.refresh_panel(submitted);
        }
        if self.host.viewport.is_some()
            && self
                .mounted_ui
                .iter()
                .any(|ui| !ui.responsive.roots.is_empty())
        {
            self.refresh_overlay();
        }
    }

    fn update_frame(&mut self, input: &InputState) {
        self.frame_count += 1;
        if let Some((_, _, frames)) = &mut self.navigation_failure {
            *frames = frames.saturating_sub(1);
            if *frames == 0 {
                self.navigation_failure = None;
            }
        }
        if !matches!(self.mode, Mode::Overworld) || self.transition.is_some() {
            self.cancel_navigation();
        }
        self.poll_watch();
        self.audio.update_frame();
        if self.flash > 0 {
            self.flash -= 1;
        }
        self.tick_npc_actors();

        // A warp fade owns the frame: input is frozen while the map switches.
        if self.transition.is_some() {
            self.pending_tap = None;
            self.update_transition();
            return;
        }

        let tapped = self.consume_tap(input);
        let input = tapped.as_ref().unwrap_or(input);

        // These input-driven panels are frozen between button edges. Actions
        // can change data or replace a panel between two retained draws.
        if matches!(
            self.mode,
            Mode::Title(_) | Mode::Menu(_) | Mode::Shop(_) | Mode::Battle(_)
        ) {
            let action = [
                GbButton::A,
                GbButton::B,
                GbButton::Start,
                GbButton::Left,
                GbButton::Right,
            ]
            .into_iter()
            .any(|key| input.is_just_pressed(key));
            if action
                && !matches!(&self.mode, Mode::Menu(s) if matches!(s.view, menu::MenuView::Root))
            {
                self.retained.invalidate();
            }
        }

        if matches!(self.mode, Mode::Overworld) {
            self.update_overworld(input);
        } else {
            match std::mem::replace(&mut self.mode, Mode::Overworld) {
            Mode::Title(state) => self.update_title(*state, input),
            Mode::Text(mut state) => {
                if input.is_just_pressed(GbButton::A) {
                    self.play_sfx_cue("confirm");
                    state.pages.pop_front();
                    if state.pages.is_empty() {
                        match state.engine {
                            Some(mut engine) => {
                                let cmd = self.signal(&mut engine, CommandResult::Void);
                                self.pump(engine, cmd, false);
                            }
                            None => {
                                // One-off line: just close the box.
                                self.mode = if self.map.is_some() {
                                    Mode::Overworld
                                } else {
                                    Mode::Idle
                                };
                            }
                        }
                    } else {
                        self.mode = Mode::Text(state);
                    }
                } else {
                    self.mode = Mode::Text(state);
                }
            }
            Mode::Choice(mut state) => {
                let n = state.options.len().max(1);
                if input.is_just_pressed(GbButton::Up) {
                    state.cursor = (state.cursor + n - 1) % n;
                    if n > 1 {
                        self.play_sfx_cue("cursor");
                    }
                } else if input.is_just_pressed(GbButton::Down) {
                    state.cursor = (state.cursor + 1) % n;
                    if n > 1 {
                        self.play_sfx_cue("cursor");
                    }
                }
                if input.is_just_pressed(GbButton::A) {
                    self.play_sfx_cue("confirm");
                    let cursor = state.cursor;
                    let mut engine = state.engine;
                    log::info!("choice picked: {cursor}");
                    let cmd = self.signal(&mut engine, CommandResult::Number(cursor as f64));
                    self.pump(engine, cmd, false);
                } else {
                    self.mode = Mode::Choice(state);
                }
            }
            Mode::Delay(mut state) => {
                if state.frames_left > 0 {
                    state.frames_left -= 1;
                }
                if state.frames_left == 0 {
                    let result = match state.service.take() {
                        None => CommandResult::Void,
                        Some(ServiceWait::Request(action)) => {
                            let accepted = self.request_device(&action);
                            if let Some(key) = action.strip_prefix("text:").filter(|_| accepted)
                            {
                                state.service = Some(ServiceWait::Editing(key.to_owned()));
                                self.mode = Mode::Delay(state);
                                return;
                            }
                            CommandResult::Bool(accepted)
                        }
                        Some(ServiceWait::Editing(key)) => {
                            if self.host.text_committed {
                                if let Some(value) = self.var(&key) {
                                    state.engine.set_var(&key, value);
                                }
                            }
                            CommandResult::Bool(self.host.text_committed)
                        }
                    };
                    let mut engine = state.engine;
                    let cmd = self.signal(&mut engine, result);
                    self.pump(engine, cmd, false);
                } else {
                    self.mode = Mode::Delay(state);
                }
            }
            Mode::Cutscene(state) => self.update_cutscene(*state),
            Mode::Approach(state) => self.update_approach(state),
            Mode::Battle(mut state) => {
                state.battle.update(input);
                if state.battle.has_pending_sfx() {
                    if self.audio.is_empty() {
                        state.battle.clear_sfx();
                    } else {
                        for cue in state.battle.take_sfx() {
                            self.play_sfx_cue(cue);
                        }
                    }
                }
                if !state.victory_music_played && state.battle.is_victory_narration() {
                    state.victory_music_played = true;
                    if let Some(v_id) = self
                        .project
                        .manifest()
                        .battle
                        .as_ref()
                        .and_then(|b| b.victory_music.clone())
                    {
                        if self.audio.has_track(&v_id) {
                            if !state.battle_bgm_pushed {
                                self.audio.push_bgm_state();
                                state.battle_bgm_pushed = true;
                            }
                            self.audio.play_music(&v_id);
                        }
                    }
                }
                if let Some(outcome) = state.battle.outcome() {
                    if state.battle_bgm_pushed {
                        self.audio.pop_bgm_state();
                    }
                    // Battle over: merge the updated active-party state back
                    // (preserving benched/left members) and inventory (win,
                    // lose AND run), then resume the suspended scene.
                    let updated = state.battle.party_state();
                    match &mut self.party_state {
                        Some(existing) => {
                            for member in updated {
                                if let Some(slot) = existing.iter_mut().find(|m| m.id == member.id)
                                {
                                    *slot = member;
                                } else {
                                    existing.push(member);
                                }
                            }
                        }
                        None => self.party_state = Some(updated),
                    }
                    self.inventory = Some(state.battle.inventory().clone());
                    let result = match outcome {
                        BattleOutcome::Win => "win",
                        BattleOutcome::Lose => "lose",
                        BattleOutcome::Run => "run",
                    };
                    // A trainer win pays the encounter's money reward (v2-d).
                    if outcome == BattleOutcome::Win {
                        self.money = self.money.saturating_add(state.battle.trainer_money());
                    }
                    // A loss arms the whiteout, which fires when the scene
                    // that receives "lose" finishes (its post-lose text
                    // plays first); any other outcome cancels a previously
                    // armed one.
                    self.pending_whiteout = outcome == BattleOutcome::Lose;
                    // The armed weather was battle-local (v2-e): it dies with
                    // the battle and is never saved.
                    self.pending_weather = None;
                    log::info!("battle ended: {result}");
                    match state.engine {
                        // Scene battle: resume the suspended scene with the
                        // outcome (its post-battle text/branches play out;
                        // finish_scene fires an armed whiteout).
                        Some(mut engine) => {
                            let cmd =
                                self.signal(&mut engine, CommandResult::Text(result.to_string()));
                            self.pump(engine, cmd, false);
                        }
                        // Sceneless (a random encounter armed by walking):
                        // win/run returns to the overworld in place; a loss
                        // goes straight to the whiteout — there is no scene
                        // whose post-lose text would play first.
                        None => {
                            if outcome == BattleOutcome::Lose {
                                self.pending_whiteout = false;
                                self.start_whiteout();
                            } else {
                                self.mode = Mode::Overworld;
                            }
                        }
                    }
                } else {
                    self.mode = Mode::Battle(state);
                }
            }
            Mode::Overworld => self.update_overworld(input),
            Mode::Menu(state) => self.update_menu(state, input),
            Mode::Shop(state) => self.update_shop(*state, input),
            Mode::Whiteout(state) => self.update_whiteout(state, input),
            // Restore Idle: the replace above defaults the mode to Overworld,
            // which would silently erase the resting state of map-less
            // projects (and with it the end card).
            Mode::Idle => {
                self.mode = Mode::Idle;
            }
            }
        }

        if !matches!(self.mode, Mode::Overworld) || self.transition.is_some() {
            self.cancel_navigation();
        }
        self.center_camera();
        self.camera.update(0.0);
    }

    /// Fade out → switch map → fade in → opening dispatch.
    fn update_transition(&mut self) {
        let Some(t) = &mut self.transition else {
            return;
        };
        if t.frames > 0 {
            t.frames -= 1;
        }
        if t.frames > 0 {
            return;
        }
        match t.phase {
            FadePhase::Out => {
                let (dest_map, dest) = (t.dest_map.clone(), (t.dest_x, t.dest_y));
                let facing = self.actor.facing();
                if self.enter_map(&dest_map, dest, facing) {
                    if let Some(t) = &mut self.transition {
                        t.phase = FadePhase::In;
                        t.frames = FADE_FRAMES;
                    }
                } else {
                    // Broken warp dest: stay put (logged by enter_map).
                    self.transition = None;
                }
            }
            FadePhase::In => {
                self.transition = None;
                // The warp is complete and the mode is a stable Overworld —
                // save before the opening dispatch can start a scene.
                self.write_save();
                self.dispatch_opening();
            }
        }
    }

    /// Free-roam input: talk on A, walk with the D-pad, warp on arrival.
    /// Start opens the pause menu (party / bag / save).
    fn update_overworld(&mut self, input: &InputState) {
        if self.map.is_none() {
            return;
        }
        if self.joy_ignore == u8::MAX {
            return;
        }
        if input.is_just_pressed(GbButton::Start) {
            self.play_sfx_cue("confirm");
            self.mode = Mode::Menu(MenuState::new());
            return;
        }
        if self.has_autonomous_npcs {
            self.tick_autonomous_npcs();
        }
        if self.has_sight_npcs && self.check_line_of_sight_encounters() {
            return;
        }
        if input.is_just_pressed(GbButton::A) {
            if let Some(npc_index) = self.faced_npc_index() {
                let prev_facing = self.npc_states.get(npc_index).map(|s| s.actor.facing());
                if let Some(state) = self.npc_states.get_mut(npc_index) {
                    let npc_tile = state.actor.tile();
                    let new_facing = direction_toward(npc_tile, self.actor.tile());
                    if state.actor.facing() != new_facing {
                        state.actor.set_facing(new_facing);
                        self.retained.invalidate();
                    }
                }
                if !self.talk_to(npc_index) {
                    if let (Some(old), Some(state)) =
                        (prev_facing, self.npc_states.get_mut(npc_index))
                    {
                        if state.actor.facing() != old {
                            state.actor.set_facing(old);
                            self.retained.invalidate();
                        }
                    }
                }
                return;
            }
            if let Some(sign_index) = self.faced_sign_index() {
                self.read_sign(sign_index);
                return;
            }
        }

        let manual = held_direction(input);
        if manual.is_some() || input.is_just_pressed(GbButton::A) {
            self.cancel_navigation();
        }
        let held = manual.or_else(|| self.navigation_direction());
        self.actor.set_running(input.is_held(GbButton::B));
        let step = {
            let map = self.map.as_ref().expect("checked above");
            let view = CollisionView {
                map,
                npc_states: &self.npc_states,
                object_states: &self.object_states,
            };
            self.actor.update(held, &view)
        };
        if let Some((tx, ty)) = step {
            self.steps_taken += 1;
            // Stairs: a tile is either a stair or a warp in practice.
            self.apply_stairs(tx, ty);
            // Warp takes priority over an encounter roll on the same tile.
            let warp = {
                let map = self.map.as_ref().expect("checked above");
                map.objects()
                    .warps
                    .iter()
                    .find(|w| (w.x, w.y) == (tx, ty) && !w.dest_map.is_empty())
                    .map(|w| (w.dest_map.clone(), w.dest_x, w.dest_y))
            };
            if let Some((dest_map, dest_x, dest_y)) = warp {
                self.transition = Some(WarpTransition::new(dest_map, dest_x, dest_y));
            } else if !self.dispatch_coord_trigger(tx, ty)
                && !(self.has_sight_npcs && self.check_line_of_sight_encounters())
            {
                self.roll_encounter(tx, ty);
            }
        }
    }

    /// Fire the highest-priority `@trigger(coords = [x, y])` route matching `(tx, ty)`
    /// on the current map (respecting `after` flag prerequisites and preserving
    /// each route's declaring scene).
    fn dispatch_coord_trigger(&mut self, tx: i32, ty: i32) -> bool {
        let (Ok(cx), Ok(cy)) = (u16::try_from(tx), u16::try_from(ty)) else {
            return false;
        };
        let Some(map) = &self.map else {
            return false;
        };
        let map_id = map.id().to_string();
        let mut candidates: Vec<(usize, i32, usize, bool, String, String)> = self
            .project
            .routes()
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.map == map_id
                    && !r.on_enter
                    && r.coords.contains(&(cx, cy))
                    && self.is_after_satisfied(r.after.as_deref())
            })
            .filter_map(|(idx, r)| {
                self.resolve_route_scene(&map_id, r).map(|scene| {
                    (
                        idx,
                        r.priority.unwrap_or(0),
                        0,
                        r.after.is_some(),
                        scene,
                        r.storyline.clone(),
                    )
                })
            })
            .collect();
        if candidates.len() > 1 && candidates.iter().any(|c| c.3) {
            let mut depth_resolver = self.after_depth_resolver();
            for c in &mut candidates {
                if c.3 {
                    c.2 = depth_resolver.depth_for(&c.4, c.0);
                }
            }
        }
        candidates.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        for (_, _, _, _, scene, storyline) in candidates {
            if self.activate(&scene, &storyline) {
                return true;
            }
        }
        false
    }

    /// Roll a random encounter after a completed step onto `(tx, ty)`: when
    /// the tile lies inside one of the map's encounter zones, draw one byte
    /// — a hit (`< rate`, the config's /256 per-step chance) picks a
    /// weighted id from the zone's table and arms a sceneless battle.
    /// Turning in place never completes a step, and battles/scenes don't run
    /// `update_overworld`, so a tile is rolled exactly once per walk onto it.
    fn roll_encounter(&mut self, tx: i32, ty: i32) {
        let (rate, table) = {
            let map = self.map.as_ref().expect("roll_encounter requires a map");
            let Some(encounters) = &map.objects().encounters else {
                return;
            };
            match encounters.zones.iter().find(|z| z.contains(tx, ty)) {
                Some(zone) => (encounters.rate, zone.table.clone()),
                None => return,
            }
        };
        if rate == 0 || table.is_empty() {
            return;
        }
        if self.overworld_rng_byte() >= rate {
            return;
        }
        let total: u64 = table.iter().map(|e| u64::from(e.weight)).sum();
        if total == 0 {
            return;
        }
        let mut pick: u64 = if total <= 256 {
            u64::from(self.overworld_rng_byte()) % total
        } else {
            let raw64 = u64::from_le_bytes(std::array::from_fn(|_| self.overworld_rng_byte()));
            ((u128::from(raw64) * u128::from(total)) >> 64) as u64
        };
        let id = table
            .iter()
            .find(|e| {
                let w = u64::from(e.weight);
                if pick < w {
                    true
                } else {
                    pick -= w;
                    false
                }
            })
            .map(|e| e.id.clone());
        if let Some(id) = id {
            self.start_overworld_battle(&id);
        }
    }

    /// The next overworld rng byte, seeding the generator on first use: a
    /// scripted stream under [`RunnerOptions::rng_script`] (deterministic
    /// test hook), else a xorshift seeded like the per-battle rng in
    /// [`build_battle`](Self::build_battle) — SystemTime entropy on native;
    /// on wasm32 the frame counter mixed with the step counter (the frame
    /// counter alone is 0 at boot there, and SystemTime panics).
    fn overworld_rng_byte(&mut self) -> u8 {
        if self.overworld_rng.is_none() {
            let rng: Box<dyn BattleRng> = match (&self.rng_script, self.rng_seed) {
                (Some(bytes), _) => Box::new(ScriptedRng::new(bytes.clone())),
                (None, Some(base_seed)) => {
                    let ow_seed = splitmix64_seed(base_seed ^ 0xA076_1D64_78BD_642F);
                    Box::new(XorshiftRng::seed(ow_seed))
                }
                (None, None) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    let seed = {
                        let nanos = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.subsec_nanos() as u64)
                            .unwrap_or(0);
                        nanos ^ self.frame_count
                    };
                    #[cfg(target_arch = "wasm32")]
                    let seed = self
                        .frame_count
                        .wrapping_add(self.steps_taken)
                        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ 0xA076_1D64_78BD_642F;
                    Box::new(XorshiftRng::seed(seed))
                }
            };
            self.overworld_rng = Some(rng);
        }
        self.overworld_rng
            .as_deref_mut()
            .expect("seeded above")
            .byte()
    }

    /// Arm a sceneless battle from a random encounter: same construction as
    /// a scene's `startBattle` ([`build_battle`](Self::build_battle) — an
    /// encounter record first, a single enemy record as the fallback), but
    /// no scene engine is suspended, so the outcome flows straight back to
    /// the overworld (win/run) or the whiteout (lose). A failed build logs
    /// (inside `build_battle`) and simply keeps the player walking.
    fn start_overworld_battle(&mut self, id: &str) {
        log::info!("random encounter: {id}");
        if let Some(battle) = self.build_battle(id) {
            let pushed = self.enter_battle_bgm(&battle);
            self.mode = Mode::Battle(Box::new(BattleState {
                engine: None,
                battle,
                battle_bgm_pushed: pushed,
                victory_music_played: false,
            }));
        }
    }

    /// Elevation transition on arrival: stair GID 1 ascends one level, GID 2
    /// descends one (both clamped to the map's level count).
    fn apply_stairs(&mut self, x: i32, y: i32) {
        let Some(map) = &self.map else {
            return;
        };
        let level = self.actor.elevation();
        let next = stair_level(map, level, x, y);
        if next != level {
            self.actor.set_elevation(next);
        }
    }

    /// The index of the visible NPC on the tile the player faces, if any.
    fn faced_npc_index(&self) -> Option<usize> {
        let map = self.map.as_ref()?;
        let (dx, dy) = direction_delta(self.actor.facing());
        let (tx, ty) = self.actor.tile();
        let faced = (tx + dx, ty + dy);
        (0..map.objects().npcs.len()).find(|&i| self.npc_tile(i) == Some(faced))
    }

    /// The index of the sign on the tile the player faces, if any.
    fn faced_sign_index(&self) -> Option<usize> {
        let map = self.map.as_ref()?;
        let (dx, dy) = direction_delta(self.actor.facing());
        let (tx, ty) = self.actor.tile();
        let faced = (tx + dx, ty + dy);
        map.objects().signs.iter().position(|s| (s.x, s.y) == faced)
    }

    /// Read the sign at `index`: its `text` is plain text, shown as one-off
    /// pages (same shape as an NPC's raw `talk` fallback).
    fn read_sign(&mut self, index: usize) {
        let Some(map) = self.map.as_ref() else {
            return;
        };
        let Some(sign) = map.objects().signs.get(index) else {
            return;
        };
        let text = sign.text.clone();
        if text.is_empty() {
            return;
        }
        self.last_text = text.clone();
        self.mode = Mode::Text(TextState {
            engine: None,
            pages: paginate_for(&text, self.screen_w, false),
            portrait: None,
        });
    }

    /// Pure query mirroring [`Self::talk_to`]: returns `true` iff talking to
    /// NPC `index` on the currently loaded map has at least one eligible
    /// `@trigger(npc = ...)` route, unrouted `talk` storyline, unrouted map
    /// `main` storyline, or plain dialogue line.
    pub(crate) fn npc_has_eligible_interaction(&self, index: usize) -> bool {
        let Some(map) = self.map.as_ref() else {
            return false;
        };
        let Some(npc) = map.objects().npcs.get(index) else {
            return false;
        };
        let map_id = map.id();
        let npc_name = npc.name.as_str();
        let npc_id_str = npc.id.to_string();
        let talk = npc.talk.as_str();

        let npc_has_any_route = self.project.routes().iter().any(|r| {
            r.map == map_id
                && !r.on_enter
                && r.npc
                    .as_deref()
                    .is_some_and(|n| (!npc_name.is_empty() && n == npc_name) || n == npc_id_str)
        });

        let has_eligible_route = self.project.routes().iter().any(|r| {
            r.map == map_id
                && !r.on_enter
                && self.is_after_satisfied(r.after.as_deref())
                && r.npc
                    .as_deref()
                    .is_some_and(|n| (!npc_name.is_empty() && n == npc_name) || n == npc_id_str)
                && self.resolve_route_scene(map_id, r).is_some_and(|scene| {
                    scene_has_authored_storyline(&self.project, &scene, &r.storyline)
                        || scene_has_fn(&self.project, &scene, &r.storyline)
                })
        });
        if has_eligible_route {
            return true;
        }

        let talk_target = (!talk.is_empty())
            .then(|| self.resolve_storyline_target(map_id, talk))
            .flatten();
        let talk_names_storyline = talk_target.is_some();
        if let Some((scene, authored_storyline)) = talk_target {
            if !self.storyline_has_explicit_route(map_id, &scene, &authored_storyline) {
                return true;
            }
        }

        if !npc_has_any_route && !talk_names_storyline {
            if let Some(scene) = self.scene_for_map(map_id) {
                if !self.storyline_has_explicit_route(map_id, &scene, "main")
                    && scene_has_fn(&self.project, &scene, "main")
                {
                    return true;
                }
            }
        }

        !talk.is_empty() && !talk_names_storyline
    }

    /// Talk dispatch for NPC `index`: matching `@trigger(npc = ...)` route →
    /// unrouted `talk` storyline → map scene `main` → raw `talk` text. Returns
    /// `true` when an interaction actually fired, consuming any pending sight
    /// encounter flag on that NPC so turning toward the player does not
    /// retrigger an automatic line-of-sight approach on the next frame.
    fn talk_to(&mut self, index: usize) -> bool {
        let (map_id, npc_name, npc_id, talk, sight_flag) = {
            let Some(map) = self.map.as_ref() else {
                return false;
            };
            let npcs = &map.objects().npcs;
            let Some(npc) = npcs.get(index) else {
                return false;
            };
            let m_id = map.id().to_string();
            let s_flag = Self::npc_sight_flag_name(&m_id, index, npc, npcs);
            (
                m_id,
                npc.name.clone(),
                npc.id,
                npc.talk.clone(),
                s_flag,
            )
        };
        let prev_sight = sight_flag
            .as_deref()
            .and_then(|k| self.flags.get(k).copied());
        let arm_sight = |this: &mut Self| {
            if let Some(ref k) = sight_flag {
                Rc::make_mut(&mut this.flags).insert(k.clone(), true);
            }
        };
        let rollback_sight = |this: &mut Self| {
            if let Some(ref k) = sight_flag {
                match prev_sight {
                    Some(v) => {
                        Rc::make_mut(&mut this.flags).insert(k.clone(), v);
                    }
                    None => {
                        Rc::make_mut(&mut this.flags).remove(k);
                    }
                }
            }
        };

        let npc_id_str = npc_id.to_string();
        let mut npc_has_any_route = false;

        // 1. Eligible `@trigger(map = ..., npc = ...)` routes matching this NPC
        //    (name, or id as a string), ordered by descending `priority`, then
        //    `after`-chain depth, then compile order, activating the route's
        //    declaring scene. Evaluating explicit routes before `npc.talk`
        //    ensures `after` prerequisites and `priority` ordering cannot be
        //    bypassed or shadowed when `npc.talk` also names a routed storyline.
        let mut npc_routes: Vec<(usize, i32, usize, bool, String, String)> = Vec::new();
        for (idx, r) in self.project.routes().iter().enumerate() {
            if r.map != map_id
                || r.on_enter
                || !r
                    .npc
                    .as_deref()
                    .is_some_and(|n| (!npc_name.is_empty() && n == npc_name) || n == npc_id_str)
            {
                continue;
            }
            npc_has_any_route = true;
            if !self.is_after_satisfied(r.after.as_deref()) {
                continue;
            }
            if let Some(scene) = self.resolve_route_scene(&map_id, r) {
                npc_routes.push((
                    idx,
                    r.priority.unwrap_or(0),
                    0,
                    r.after.is_some(),
                    scene,
                    r.storyline.clone(),
                ));
            }
        }
        if npc_routes.len() > 1 && npc_routes.iter().any(|c| c.3) {
            let mut depth_resolver = self.after_depth_resolver();
            for c in &mut npc_routes {
                if c.3 {
                    c.2 = depth_resolver.depth_for(&c.4, c.0);
                }
            }
        }
        if npc_routes.len() > 1 {
            npc_routes.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
        for (_, _, _, _, scene, storyline) in npc_routes {
            arm_sight(self);
            if self.activate(&scene, &storyline) {
                return true;
            }
            rollback_sight(self);
        }

        // 2. The talk field names an unrouted storyline handler (either by its
        //    authored name `"help"` or its generated export `"storyline_help"`).
        //    Resolve to the true authored storyline identity before checking
        //    explicit routes so `"storyline_help"` cannot bypass an unmet
        //    `after` prerequisite on `@storyline("help")`.
        let talk_target = (!talk.is_empty())
            .then(|| self.resolve_storyline_target(&map_id, &talk))
            .flatten();
        let talk_names_storyline = talk_target.is_some();
        if let Some((scene, authored_storyline)) = talk_target {
            if !self.storyline_has_explicit_route(&map_id, &scene, &authored_storyline) {
                arm_sight(self);
                if self.activate(&scene, &authored_storyline) {
                    return true;
                }
                rollback_sight(self);
            }
        }

        // 3. The map scene's unrouted `main` storyline (only when this NPC does
        //    not own locked `@trigger(npc = ...)` routes or a locked storyline
        //    reference).
        if !npc_has_any_route && !talk_names_storyline {
            if let Some(scene) = self.scene_for_map(&map_id) {
                if !self.storyline_has_explicit_route(&map_id, &scene, "main")
                    && scene_has_fn(&self.project, &scene, "main")
                {
                    arm_sight(self);
                    if self.activate(&scene, "main") {
                        return true;
                    }
                    rollback_sight(self);
                }
            }
        }

        // 4. The talk field is plain dialogue prose (not a storyline symbol) —
        //    show it as a one-off line.
        if !talk.is_empty() && !talk_names_storyline {
            arm_sight(self);
            self.last_text = talk.clone();
            self.mode = Mode::Text(TextState {
                engine: None,
                pages: paginate_for(&talk, self.screen_w, false),
                portrait: None,
            });
            return true;
        }
        false
    }

    // ── rendering ───────────────────────────────────────────────────────────

    /// Render a complete frame onto any output surface, including a fresh buffer.
    pub fn draw(&mut self, fb: &mut FrameBuffer) {
        if self.retained.target == fb.data.as_ptr() as usize {
            self.retained.invalidate();
        }
        self.draw_full(fb);
    }

    fn draw_full(&self, fb: &mut FrameBuffer) {
        self.draw_map_region(fb, (0, 0));
        self.draw_overlay(fb, false);
        fb.mark_all_dirty();
    }

    fn draw_map_region(&self, fb: &mut FrameBuffer, origin: (i32, i32)) {
        let Some(map) = &self.map else {
            fb.clear(Rgba::rgb(0x10, 0x10, 0x18));
            return;
        };
        fb.clear(Rgba::BLACK);
        let camera = self.camera_pixels();
        let level = self.actor.elevation() as i32;
        let size = (fb.width.min(self.screen_w), fb.height.min(self.screen_h));
        let elapsed_ms = self.frame_count * 1000 / 60;
        let (cx, cy) = (camera.0 + origin.0, camera.1 + origin.1);
        if let Err(e) = map.render_filtered_at(fb, camera, origin, size, elapsed_ms, |l| l <= level)
        {
            log::warn!("map render: {e:#}");
        }
        self.draw_live_npcs(fb, cx, cy);
        self.draw_player(fb, cx, cy);
        self.draw_player_emotion(fb, cx, cy);
        if let Err(e) = map.render_filtered_at(fb, camera, origin, size, elapsed_ms, |l| l > level)
        {
            log::warn!("map render: {e:#}");
        }
        self.draw_weather_and_tint(fb, origin);
        self.draw_navigation_marker(fb, cx, cy);
    }

    fn camera_pixels(&self) -> (i32, i32) {
        (
            self.camera.position.x.round() as i32,
            self.camera.position.y.round() as i32,
        )
    }

    fn draw_overlay(&self, fb: &mut FrameBuffer, retain: bool) -> Option<list::ListCursor> {
        if let Mode::Title(state) = &self.mode {
            self.draw_title(fb, state);
            if let Some(list) = self.touch_list() {
                list.draw(fb);
            }
            return None;
        }
        self.draw_mounted_ui(fb);
        let mut cursor = None;
        match &self.mode {
            Mode::Text(state) if self.panel.is_some() => {
                if state.pages.front().is_some() {
                    if let Some(key) = state.portrait.as_deref() {
                        self.draw_portrait_badge(fb, key);
                    }
                }
            }
            Mode::Choice(_) | Mode::Whiteout(_) | Mode::Menu(_) | Mode::Shop(_)
                if self.panel.is_some() => {}
            Mode::Text(state) => {
                if let Some(page) = state.pages.front() {
                    self.draw_textbox_with_portrait(fb, page, state.portrait.as_deref());
                }
            }
            Mode::Choice(state) => {
                let drew_custom = if !self.touch_ui {
                    if let Some(cached) = self
                        .project
                        .system_ui()
                        .system_screen(system_ui::SystemScreenSlot::ChoiceBox)
                    {
                        let mut ctx = self.ui_context(&serde_json::Map::new());
                        ctx.set("prompt", dotzuki_renderer::layout_engine::types::DataValue::Str(state.context_text.clone()));
                        ctx.set("text", dotzuki_renderer::layout_engine::types::DataValue::Str(state.context_text.clone()));
                        ctx.set(
                            "has_prompt",
                            dotzuki_renderer::layout_engine::types::DataValue::Bool(!state.context_text.is_empty()),
                        );
                        ctx.set("cursor", dotzuki_renderer::layout_engine::types::DataValue::Int(state.cursor as i64));
                        let opt_vals: Vec<dotzuki_renderer::layout_engine::types::DataValue> = state
                            .options
                            .iter()
                            .cloned()
                            .map(dotzuki_renderer::layout_engine::types::DataValue::Str)
                            .collect();
                        ctx.set("options", dotzuki_renderer::layout_engine::types::DataValue::List(opt_vals.clone()));
                        ctx.set("items", dotzuki_renderer::layout_engine::types::DataValue::List(opt_vals));
                        self.render_cached_gui(fb, cached, &ctx)
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !drew_custom {
                    if !state.context_text.is_empty() {
                        if !self.touch_ui
                            && self
                                .project
                                .system_ui()
                                .system_screen(system_ui::SystemScreenSlot::DialogBox)
                                .is_some()
                        {
                            self.draw_textbox_with_portrait(fb, &state.context_text, None);
                        } else {
                            self.draw_prompt(fb, &state.context_text);
                        }
                    }
                    if !self.touch_ui {
                        list::draw_list_themed(
                            fb,
                            &state.options,
                            state.cursor,
                            list::Placement::AboveDialogue,
                            false,
                            self.project.ui_theme(),
                        );
                    }
                }
            }
            Mode::Battle(state) => {
                let mut drew_custom = false;
                if !self.touch_ui && self.panel.is_none() {
                    if let Some(cached) = self
                        .project
                        .system_ui()
                        .system_screen(system_ui::SystemScreenSlot::BattleHud)
                    {
                        state.battle.draw_stage_only(fb);
                        let mut ctx = self.ui_context(&serde_json::Map::new());
                        state.battle.hud_context_bindings(&mut ctx);
                        if self.render_cached_gui(fb, cached, &ctx) {
                            state.battle.draw_entry_wipe_overlay(fb);
                            drew_custom = true;
                        }
                    }
                }
                if !drew_custom {
                    cursor = state.battle.draw_with_cursor_themed(
                        fb,
                        retain,
                        self.touch_ui,
                        self.panel.is_some(),
                        self.project.ui_theme(),
                    );
                }
            }
            Mode::Menu(state) => cursor = self.draw_menu(fb, state, retain),
            Mode::Shop(state) => cursor = self.draw_shop(fb, state, retain),
            Mode::Whiteout(state) => {
                if let Some(page) = state.pages.front() {
                    self.draw_textbox_with_portrait(fb, page, None);
                }
            }
            Mode::Idle if self.map.is_none() => {
                // Dialogue-only projects end here: show a small end card
                // instead of leaving a void on screen.
                draw_end_card(fb, &self.project.manifest().name, &self.lang);
            }
            _ => {}
        }

        if let Some(list) = self.touch_list() {
            list.draw(fb);
        }

        // Fade overlays (warp transition / cosmetic flash).
        let darkness = match &self.transition {
            Some(t) => match t.phase {
                FadePhase::Out => 1.0 - t.frames as f32 / FADE_FRAMES as f32,
                FadePhase::In => t.frames as f32 / FADE_FRAMES as f32,
            },
            None if self.flash > 0 => 0.5 * self.flash as f32 / FLASH_FRAMES as f32,
            None => 0.0,
        };
        if darkness > 0.0 {
            darken(fb, 1.0 - darkness.clamp(0.0, 1.0));
        }

        // The whiteout's blackout phase covers everything.
        if let Mode::Whiteout(state) = &self.mode {
            if state.blackout > 0 {
                fb.fill_rect(0, 0, fb.width, fb.height, Rgba::BLACK);
            }
        }
        cursor
    }

    fn draw_player(&self, fb: &mut FrameBuffer, cam_x: i32, cam_y: i32) {
        let tile = self
            .map
            .as_ref()
            .map(|m| m.tile_size().0 as i32)
            .unwrap_or(16);
        let foot_x = self.actor.px().round() as i32 - cam_x;
        let foot_y = self.actor.py().round() as i32 - cam_y;
        if let Some(sprite) = &self.player_sprite {
            let col = frame_col(
                self.actor.locomotion(),
                self.actor.step_phase(),
                sprite.cols,
            );
            sprite.draw_on_tile(fb, self.actor.facing_row(), col, foot_x, foot_y, tile);
            return;
        }
        draw_person(
            fb,
            foot_x,
            foot_y,
            tile,
            self.actor.facing(),
            &PLAYER_COLORS,
        );
    }

    fn center_camera(&mut self) {
        let tile = self
            .map
            .as_ref()
            .map(|m| m.tile_size().0 as i32)
            .unwrap_or(16);
        let cx = self.actor.px() + (tile / 2) as f32;
        let cy = self.actor.py() + (tile / 2) as f32;
        self.camera.follow_target(Vec2::new(
            cx - self.screen_w as f32 / 2.0,
            cy - self.screen_h as f32 / 2.0,
        ));
    }

    // ── introspection (headless driver, tests) ──────────────────────────────

    /// Switch the current score, or stop it. An unknown id leaves playback intact.
    pub fn select_music(&mut self, id: Option<&str>) -> bool {
        match id {
            Some(id) if self.audio.has_track(id) => self.audio.play_music(id),
            Some(_) => return false,
            None => self.audio.stop_music(),
        }
        true
    }

    /// The currently loaded map id (`None` in dialogue-only mode).
    pub fn current_map_id(&self) -> Option<&str> {
        self.map.as_ref().map(RuntimeMap::id)
    }

    /// A persistent story flag's value (defaults to `false`). Consults any
    /// actively suspended scene VM first so synchronous `setFlag(...)` calls
    /// inside an in-flight storyline are immediately visible.
    pub fn flag(&self, name: &str) -> bool {
        if let Some(vm) = self.active_scene_vm() {
            return vm.get_flag(name);
        }
        self.flags.get(name).copied().unwrap_or(false)
    }

    fn active_scene_vm(&self) -> Option<&SceneVm> {
        match &self.mode {
            Mode::Text(s) => s.engine.as_ref(),
            Mode::Choice(s) => Some(&s.engine),
            Mode::Delay(s) => Some(&s.engine),
            Mode::Cutscene(s) => Some(&s.engine),
            Mode::Battle(s) => s.engine.as_ref(),
            Mode::Shop(s) => Some(&s.engine),
            _ => None,
        }
    }

    pub(crate) fn active_scene_vm_mut(&mut self) -> Option<&mut SceneVm> {
        match &mut self.mode {
            Mode::Text(s) => s.engine.as_mut(),
            Mode::Choice(s) => Some(&mut s.engine),
            Mode::Delay(s) => Some(&mut s.engine),
            Mode::Cutscene(s) => Some(&mut s.engine),
            Mode::Battle(s) => s.engine.as_mut(),
            Mode::Shop(s) => Some(&mut s.engine),
            _ => None,
        }
    }

    /// The text page currently on screen, if a textbox is open (including
    /// the game-over whiteout message).
    pub fn dialogue_text(&self) -> Option<&str> {
        match &self.mode {
            Mode::Text(state) => state.pages.front().map(String::as_str),
            Mode::Whiteout(state) if state.blackout == 0 => state.pages.front().map(String::as_str),
            _ => None,
        }
    }

    /// The choice options currently on screen, if a choice menu is open.
    pub fn choice_options(&self) -> Option<&[String]> {
        self.choice_menu().map(|(options, _)| options)
    }

    /// Options and highlighted index together for accessible player controls.
    pub fn choice_menu(&self) -> Option<(&[String], usize)> {
        match &self.mode {
            Mode::Choice(state) => Some((&state.options, state.cursor)),
            _ => None,
        }
    }

    /// The live battle, if one is running (test/debug introspection).
    pub fn battle(&self) -> Option<&Battle> {
        match &self.mode {
            Mode::Battle(state) => Some(&state.battle),
            _ => None,
        }
    }

    /// The persistent party state, once a battle has completed or a save
    /// restored one (test/debug introspection).
    pub fn party_state(&self) -> Option<&[PartyMemberState]> {
        self.party_state.as_deref()
    }

    /// The persistent battle inventory, once a battle has completed or a
    /// save restored one (test/debug introspection).
    pub fn inventory(&self) -> Option<&HashMap<String, u32>> {
        self.inventory.as_ref()
    }

    /// The player's current money (test/debug introspection).
    pub fn money(&self) -> u32 {
        self.money
    }

    /// The rows the open Start menu currently displays (root labels, party
    /// detail lines, bag rows, target rows, or the note text); `None` when
    /// the menu is closed (test/debug introspection).
    pub fn menu_lines(&self) -> Option<Vec<String>> {
        match &self.mode {
            Mode::Menu(state) => Some(self.menu_lines_for(state)),
            _ => None,
        }
    }

    /// The item rows the open shop displays (`×`-prefixed when
    /// unaffordable), plus the transient note as a final row when one is
    /// showing; `None` when no shop is open (test/debug introspection).
    pub fn shop_lines(&self) -> Option<Vec<String>> {
        match &self.mode {
            Mode::Shop(state) => Some(self.shop_lines_for(state)),
            _ => None,
        }
    }

    /// `true` while the game-over whiteout owns the screen (blackout or
    /// message phase; test/debug introspection).
    pub fn whiteout_active(&self) -> bool {
        matches!(self.mode, Mode::Whiteout(_))
    }

    /// The player's current tile.
    pub fn player_tile(&self) -> (i32, i32) {
        self.actor.tile()
    }

    /// The player's current elevation level (multi-level maps; test/debug
    /// introspection).
    pub fn player_elevation(&self) -> u8 {
        self.actor.elevation()
    }

    /// `true` when tile `(x, y)` is map-solid on the current map (solid when
    /// there is no map). NPC occupancy is not included; test/debug helper.
    pub fn is_blocked(&self, x: i32, y: i32) -> bool {
        match &self.map {
            Some(map) => map.is_blocked(x, y),
            None => true,
        }
    }

    /// The audio subsystem (test/debug introspection).
    pub fn audio(&self) -> &RunnerAudio {
        &self.audio
    }

    /// Mutable access to the audio subsystem (test/debug introspection).
    pub fn audio_mut(&mut self) -> &mut RunnerAudio {
        &mut self.audio
    }

    /// Pull `frames` stereo PCM frames (44100 Hz, interleaved L/R `f32`,
    /// length `2 * frames`) from the audio engine — the render path for
    /// hosts without an audio callback thread (the WASM shell feeding
    /// WebAudio). Empty unless [`RunnerOptions::pcm_audio`] is on and a play
    /// command has arrived.
    pub fn render_audio(&mut self, frames: usize) -> Vec<f32> {
        if !self.host.device.audible() {
            return Vec::new();
        }
        self.audio.render_samples(frames)
    }

    /// Append interleaved stereo PCM to a host queue when audio has started.
    pub fn append_audio(&mut self, frames: usize, samples: &mut Vec<f32>) {
        if self.host.device.audible() {
            self.audio.append_samples(frames, samples);
        }
    }

    /// Fill caller-owned stereo PCM; returns the number of rendered samples.
    pub fn render_audio_into(&mut self, out: &mut [f32]) -> usize {
        if !self.host.device.audible() {
            out.fill(0.);
            return 0;
        }
        self.audio.render_samples_into(out)
    }

    /// Teleport the player (test/debug helper; no scene side effects).
    pub fn debug_place(&mut self, x: i32, y: i32, facing: Direction) {
        self.cancel_navigation();
        self.actor.place(x, y, facing);
        self.center_camera();
        self.camera.update(0.0);
    }

    /// Frames updated so far.
    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }
}

/// Per-dispatch memoized resolver for context-aware `@trigger(..., after = ...)`
/// chain depths. Pre-indexes compiled routes by storyline name and pre-resolves
/// owning scenes once in `O(R)`, caching every acyclic `(ctx_scene, route_idx)`
/// evaluation while retaining exact stack-position cycle handling.
struct AfterDepthResolver<'a> {
    game: &'a RunnerGame,
    routes: &'a [dotzuki_engine_dsl::compiler::RouteEntry],
    resolved_scenes: Vec<Option<String>>,
    by_storyline: HashMap<&'a str, Vec<usize>>,
    memo: HashMap<(String, usize), usize>,
}

impl<'a> AfterDepthResolver<'a> {
    fn new(game: &'a RunnerGame) -> Self {
        let routes = game.project.routes();
        let mut resolved_scenes = Vec::with_capacity(routes.len());
        let mut by_storyline: HashMap<&'a str, Vec<usize>> = HashMap::new();
        for (idx, r) in routes.iter().enumerate() {
            let scene = game
                .resolve_route_scene(&r.map, r)
                .or_else(|| r.scene.clone());
            resolved_scenes.push(scene);
            by_storyline
                .entry(r.storyline.as_str())
                .or_default()
                .push(idx);
        }
        Self {
            game,
            routes,
            resolved_scenes,
            by_storyline,
            memo: HashMap::new(),
        }
    }

    fn depth_for(&mut self, ctx_scene: &str, route_idx: usize) -> usize {
        let mut stack = Vec::new();
        self.eval(ctx_scene, route_idx, &mut stack).0
    }

    /// Returns `(depth, earliest_open_cycle_stack_pos)`. A `None` second element
    /// means the computed depth did not depend on breaking a cycle to any
    /// ancestor strictly above this frame, so it is safe to store in `memo`.
    fn eval(
        &mut self,
        ctx_scene: &str,
        route_idx: usize,
        stack: &mut Vec<(String, usize)>,
    ) -> (usize, Option<usize>) {
        let Some(route) = self.routes.get(route_idx) else {
            return (0, None);
        };
        let Some(target) = route.after.as_deref() else {
            return (0, None);
        };
        let key = (ctx_scene.to_string(), route_idx);
        if let Some(&cached) = self.memo.get(&key) {
            return (cached, None);
        }
        if let Some(pos) = stack
            .iter()
            .position(|(s, idx)| *idx == route_idx && s == ctx_scene)
        {
            return (0, Some(pos));
        }
        // Also guard against same-route cycles entered under a different scene context.
        if let Some(pos) = stack.iter().position(|(_, idx)| *idx == route_idx) {
            return (0, Some(pos));
        }

        let Some(matching_idxs) = self.by_storyline.get(target) else {
            self.memo.insert(key, 1);
            return (1, None);
        };

        let same_slot = |a: &dotzuki_engine_dsl::compiler::RouteEntry,
                         b: &dotzuki_engine_dsl::compiler::RouteEntry|
         -> bool {
            (a.on_enter && b.on_enter)
                || (!a.on_enter
                    && !b.on_enter
                    && ((a.npc.is_some() && a.npc == b.npc)
                        || (!a.coords.is_empty() && a.coords.iter().any(|c| b.coords.contains(c)))))
        };

        let mut best_tier = u8::MAX;
        let mut candidates: Vec<(u8, usize)> = Vec::new();
        for &cand_idx in matching_idxs {
            if cand_idx == route_idx {
                continue;
            }
            let cand = &self.routes[cand_idx];
            let cand_scene = self.resolved_scenes[cand_idx].as_deref();
            let same_scene = cand_scene == Some(ctx_scene);
            let same_map = cand.map == route.map;
            let tier = if same_scene && same_map && same_slot(cand, route) {
                0
            } else if same_scene && same_map {
                1
            } else if same_scene {
                2
            } else if same_map {
                3
            } else {
                4
            };
            if tier < best_tier {
                best_tier = tier;
            }
            candidates.push((tier, cand_idx));
        }

        if candidates.is_empty() {
            self.memo.insert(key, 1);
            return (1, None);
        }

        candidates.retain(|(tier, _)| *tier == best_tier);

        let mut owners: Vec<(Option<String>, String, Vec<usize>)> = Vec::new();
        for (_, cand_idx) in candidates {
            let cand_scene = self.resolved_scenes[cand_idx].clone();
            let cand_map = self.routes[cand_idx].map.clone();
            if let Some((_, _, list)) = owners
                .iter_mut()
                .find(|(s, m, _)| *s == cand_scene && *m == cand_map)
            {
                list.push(cand_idx);
            } else {
                owners.push((cand_scene, cand_map, vec![cand_idx]));
            }
        }

        let my_pos = stack.len();
        stack.push(key.clone());
        let mut earliest_above: Option<usize> = None;
        let mut min_across_owners: Option<usize> = None;

        for (owner_scene, owner_map, idxs) in owners {
            let any_satisfied = idxs
                .iter()
                .any(|&i| self.game.is_after_satisfied(self.routes[i].after.as_deref()));
            let next_scene = owner_scene.unwrap_or(owner_map);
            let mut max_for_owner = 0usize;
            for cand_idx in idxs {
                if any_satisfied
                    && !self
                        .game
                        .is_after_satisfied(self.routes[cand_idx].after.as_deref())
                {
                    continue;
                }
                let (d, child_cycle) = self.eval(&next_scene, cand_idx, stack);
                if let Some(c_pos) = child_cycle {
                    if c_pos < my_pos {
                        earliest_above = Some(earliest_above.map_or(c_pos, |cur| cur.min(c_pos)));
                    }
                }
                if d > max_for_owner {
                    max_for_owner = d;
                }
            }
            min_across_owners = Some(match min_across_owners {
                Some(cur) => cur.min(max_for_owner),
                None => max_for_owner,
            });
        }
        stack.pop();

        let depth = 1usize.saturating_add(min_across_owners.unwrap_or(0));
        if earliest_above.is_none() {
            self.memo.insert(key, depth);
        }
        (depth, earliest_above)
    }
}

include!("navigation.rs");

#[cfg(all(test, feature = "watch", not(target_arch = "wasm32")))]
mod round44_watch_tests {
    use super::*;
    use dotzuki_engine::render_config::RenderConfig;
    use std::fs;

    #[test]
    fn apply_watch_batch_rebuilds_open_party_screen_cache_on_record_edit() {
        let dir = std::env::temp_dir().join(format!(
            "dotzuki-runner-party-watch-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data/heroes")).unwrap();
        fs::create_dir_all(dir.join("data/spells")).unwrap();
        fs::create_dir_all(dir.join("data/items")).unwrap();
        fs::create_dir_all(dir.join("data/maps/Town")).unwrap();

        fs::write(
            dir.join(".dotzuki-editor.json"),
            r#"{
              "name": "WatchParty",
              "dataRoot": "./data",
              "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "data", "type": "data", "enabled": true, "config": { "tables": [
                  { "id": "heroes", "dir": "heroes", "fields": [] },
                  { "id": "spells", "dir": "spells", "fields": [] },
                  { "id": "items", "dir": "items", "fields": [] }
                ] } }
              ],
              "game": { "entryMap": "Town", "titleScreen": false },
              "battle": {
                "party": { "table": "heroes", "starting": ["aria"] },
                "skills": { "table": "spells" },
                "items": { "table": "items" }
              }
            }"#,
        )
        .unwrap();
        let hero_path = dir.join("data/heroes/aria.json");
        fs::write(
            &hero_path,
            r#"{"id":"aria","name":"Aria","hp":40,"atk":11,"def":7,"spd":9,"skills":["ember"]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("data/spells/ember.json"),
            r#"{"id":"ember","name":"Ember","power":20}"#,
        )
        .unwrap();
        fs::write(
            dir.join("data/spells/blizzard.json"),
            r#"{"id":"blizzard","name":"Blizzard","power":50}"#,
        )
        .unwrap();
        fs::write(
            dir.join("data/maps/Town/map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"ground","width":2,"height":2,"data":[1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut tile_png = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut tile_png),
            &vec![90u8; 16 * 16 * 4],
            16,
            16,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        fs::write(dir.join("data/maps/Town/tileset.png"), tile_png).unwrap();

        let proj = LoadedProject::load(&dir).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                write_saves: false,
                external_saves: false,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        let tap = |g: &mut RunnerGame, btn: GbButton| {
            let mut inp = InputState::new();
            inp.set_from_bitmask(btn.bit_mask());
            g.update(&inp);
            inp.begin_frame();
            inp.set_from_bitmask(0);
            g.update(&inp);
        };
        // Open Start menu -> select row 0 ("Party")
        tap(&mut game, GbButton::Start);
        tap(&mut game, GbButton::A);
        let before_lines = game.menu_lines().unwrap().join("\n");
        assert!(
            before_lines.contains("ATK 11") && before_lines.contains("Ember"),
            "expected initial party details, got:\n{before_lines}"
        );
        let mut fb_before = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
        game.draw(&mut fb_before);

        // Edit hero's stats & skill list on disk while Party screen stays open!
        fs::write(
            &hero_path,
            r#"{"id":"aria","name":"Aria","hp":40,"atk":77,"def":25,"spd":33,"skills":["blizzard"]}"#,
        )
        .unwrap();
        let canon_hero = fs::canonicalize(&hero_path).unwrap_or(hero_path);
        game.apply_watch_batch(vec![canon_hero]);

        let after_lines = game.menu_lines().unwrap().join("\n");
        assert!(
            after_lines.contains("ATK 77")
                && after_lines.contains("Blizzard")
                && !after_lines.contains("Ember"),
            "open Party screen must immediately reflect hot-reloaded hero record, got:\n{after_lines}"
        );
        let mut fb_after = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
        game.draw(&mut fb_after);
        assert_ne!(
            fb_before.data, fb_after.data,
            "rendered Party framebuffer must update without closing and reopening the menu"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_watch_batch_and_watcher_reload_gui_and_theme_files() {
        let dir = std::env::temp_dir().join(format!(
            "dotzuki_watch_gui_theme_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("assets/ui")).unwrap();
        fs::create_dir_all(dir.join("assets/scenes")).unwrap();
        fs::write(
            dir.join(".dotzuki-editor.json"),
            r#"{
              "name": "WatchGuiTheme",
              "dataRoot": "./data",
              "activities": [
                { "id": "ui", "type": "ui", "enabled": true, "config": { "guiRoot": "assets/ui" } }
              ],
              "game": { "scenesDir": "assets/scenes", "entryScene": "Intro", "titleScreen": false }
            }"#,
        )
        .unwrap();
        fs::write(
            dir.join("assets/scenes/Intro.scene"),
            "game_scene Intro {\n  @storylines {\n    @speaker(\"Guide\") {\n      \"Hello watch!\"\n    }\n  }\n}\n",
        )
        .unwrap();
        let theme_path = dir.join("assets/ui/main.theme");
        fs::write(
            &theme_path,
            "@theme default {\n  surface = \"#112233\"\n  badge = \"#445566\"\n}\n",
        )
        .unwrap();

        let mut watcher =
            crate::watch::ProjectWatcher::new(&[dir.join("assets/ui")]).expect("watch assets/ui");

        let proj = LoadedProject::load(&dir).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                write_saves: false,
                external_saves: false,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
        game.draw(&mut fb);
        let has_col = |buf: &FrameBuffer, c: [u8; 3]| {
            buf.data
                .chunks_exact(4)
                .any(|p| p[0] == c[0] && p[1] == c[1] && p[2] == c[2])
        };
        assert!(has_col(&fb, [0x11, 0x22, 0x33]));

        // Modify `.theme` and write a new `dialog_box.gui` on disk, then route through `apply_watch_batch`!
        let gui_path = dir.join("assets/ui/dialog_box.gui");
        fs::write(
            &theme_path,
            "@theme default {\n  surface = \"#224433\"\n  badge = \"#ee7733\"\n}\n",
        )
        .unwrap();
        fs::write(
            &gui_path,
            r#"screen DialogBox {
  panel {
    rect = {tx: 0, ty: 24, tw: 40, th: 6}
    pixel_rect {
      rect = {tx: 1, ty: 25, tw: 1, th: 1}
      px = 10
      py = 200
      pw = 10
      ph = 10
      color = "@theme.badge"
    }
  }
}"#,
        )
        .unwrap();

        // Wait briefly for OS fs notify events so we also exercise ProjectWatcher's `.gui`/`.theme` filter,
        // falling back to the explicit paths if the CI container coalesces inotify delivery.
        let mut polled = Vec::new();
        for _ in 0..20 {
            polled.extend(watcher.poll_events());
            if polled.iter().any(|p| p.extension().and_then(|e| e.to_str()) == Some("gui"))
                && polled.iter().any(|p| p.extension().and_then(|e| e.to_str()) == Some("theme"))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if polled.is_empty() {
            polled.push(fs::canonicalize(&theme_path).unwrap_or(theme_path));
            polled.push(fs::canonicalize(&gui_path).unwrap_or(gui_path));
        }
        game.apply_watch_batch(polled);

        game.draw(&mut fb);
        assert!(
            has_col(&fb, [0x22, 0x44, 0x33]) && has_col(&fb, [0xEE, 0x77, 0x33]),
            "apply_watch_batch on .theme and .gui edits must hot-reload theme tokens and system .gui screens"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
