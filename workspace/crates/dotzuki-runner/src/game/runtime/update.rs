impl RunnerGame {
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

}
