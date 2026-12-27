impl RunnerGame {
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

}
