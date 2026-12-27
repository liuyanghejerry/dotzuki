impl RunnerGame {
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

include!("../navigation.rs");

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
