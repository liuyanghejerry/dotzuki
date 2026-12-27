impl RunnerGame {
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

}
