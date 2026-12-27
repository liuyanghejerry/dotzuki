impl RunnerGame {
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
}
