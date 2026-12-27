impl RunnerGame {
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

}
