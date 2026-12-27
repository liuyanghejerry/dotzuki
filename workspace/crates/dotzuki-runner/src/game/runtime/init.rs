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

}
