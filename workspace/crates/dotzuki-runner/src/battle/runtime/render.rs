impl Battle {
    // ── rendering ───────────────────────────────────────────────────────────

    /// Draw the battle screen: a two-tone field with placeholder combatant
    /// blobs, an enemy panel (name, element, HP bar) up top, a player panel
    /// (name, HP bar, MP) below, and the current menu or narration line at
    /// the bottom.
    pub fn draw(&self, fb: &mut FrameBuffer) {
        self.draw_with_cursor(fb, false, false, false);
    }

    /// Highlighted option in the current battle menu.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub(crate) fn set_menu_cursor(&mut self, row: usize) {
        self.cursor = row;
    }

    pub(crate) fn can_go_back(&self) -> bool {
        matches!(self.phase, Phase::Skills | Phase::Party | Phase::Items | Phase::ItemTarget { .. })
    }

    pub(crate) fn command_prompt(&self) -> &'static str {
        match &self.phase {
            Phase::Root => "What will you do?",
            Phase::Skills => "Choose a skill!",
            Phase::Party => "Switch to whom?",
            Phase::Items => "Use which item?",
            Phase::ItemTarget { .. } => "Use on whom?",
            Phase::ForcedSwitch => "Choose your next fighter!",
            Phase::Narrate { .. } => "",
        }
    }

    fn combatant_anim_offset_and_frame(&self, side: Side, combatant: &Combatant) -> (i32, i32, bool, u32) {
        let mut dx = 0i32;
        let dy = 0i32;
        let mut flash = false;
        let mut lunging = false;
        if let Some(lunge) = &self.anim.lunge_fx {
            if lunge.side == side {
                lunging = true;
                let phase = 12i32.saturating_sub(lunge.timer as i32);
                let dist = if phase <= 4 {
                    phase * 3
                } else {
                    ((12 - phase) * 12 / 8).max(0)
                };
                match side {
                    Side::Player => dx += dist,
                    Side::Enemy => dx -= dist,
                }
            }
        }
        if let Some(hit) = &self.anim.hit_fx {
            if hit.side == side {
                let amp = ((hit.timer as i32 + 1) / 3).max(1);
                dx += if (hit.timer / 2).is_multiple_of(2) {
                    amp
                } else {
                    -amp
                };
                flash = (hit.timer / 2) % 2 == 1;
            }
        }
        let frame = match &combatant.sprite {
            Some(spr) if spr.frame_count >= 2 => {
                if lunging {
                    1
                } else {
                    (self.anim.tick / 24) % spr.frame_count
                }
            }
            _ => 0,
        };
        (dx, dy, flash, frame)
    }

    fn draw_combatant_visual(
        &self,
        fb: &mut FrameBuffer,
        side: Side,
        combatant: &Combatant,
        x: i32,
        y: i32,
        size: i32,
    ) {
        let (ox, oy, flash, frame) = self.combatant_anim_offset_and_frame(side, combatant);
        let (cx, cy) = (x + ox, y + oy);
        if let Some(sprite) = &combatant.sprite {
            sprite.draw(fb, frame, cx, cy, size, size, flash);
        } else {
            let color = if flash {
                Rgba::rgb(0xF8, 0xF8, 0xF8)
            } else {
                blob_color(&combatant.id)
            };
            draw_blob(fb, cx, cy, size, color);
        }
    }

    pub(crate) fn draw_with_cursor(
        &self,
        fb: &mut FrameBuffer,
        retain: bool,
        touch_ui: bool,
        external_panel: bool,
    ) -> Option<ListCursor> {
        self.draw_with_cursor_themed(fb, retain, touch_ui, external_panel, &UiTheme::classic())
    }

    /// Draw only the battlefield stage (sky/horizon/ground, combatant sprites/blobs,
    /// and active VFX/damage popups) so a custom `BattleHud.gui` overlay can render
    /// status panels and menus on top.
    pub(crate) fn draw_stage_only(&self, fb: &mut FrameBuffer) {
        let sw = fb.width();
        let sh = fb.height();
        let compact = sw < 240 || sh < 200;
        let dialog_h = (crate::game::dialog_area_for(sw, sh).th * 8).min(sh);
        let avail_h = sh.saturating_sub(dialog_h);
        let horizon = if compact {
            (avail_h * 3 / 5).max(24)
        } else {
            (sh * 130 / 240).max(64)
        };
        fb.fill_rect(0, 0, sw, sh, Rgba::rgb(0x18, 0x18, 0x28));
        fb.fill_rect(0, horizon.saturating_sub(4), sw, 4, Rgba::rgb(0x26, 0x2A, 0x3C));
        fb.fill_rect(0, horizon, sw, sh - horizon, Rgba::rgb(0x20, 0x2A, 0x20));

        let (enemy_spr, player_spr) = if compact {
            let sz = (avail_h / 2).clamp(20, 40) as i32;
            (sz, sz)
        } else {
            (56i32, 64i32)
        };
        let enemy_x = if compact {
            (sw as i32 - enemy_spr - 4).max(0)
        } else {
            sw as i32 - 92
        };
        let enemy_y = if compact { 4i32 } else { 28i32 };
        let player_x = if compact { 4i32 } else { 24i32 };
        let player_y = if compact {
            (horizon as i32 - player_spr / 2).max(0)
        } else {
            horizon as i32 - 22
        };
        self.draw_combatant_visual(fb, Side::Enemy, &self.enemy, enemy_x, enemy_y, enemy_spr);
        self.draw_combatant_visual(
            fb,
            Side::Player,
            self.player(),
            player_x,
            player_y,
            player_spr,
        );
        self.draw_vfx_and_popups(
            fb,
            (player_x, player_y, player_spr),
            (enemy_x, enemy_y, enemy_spr),
        );
    }

    pub(crate) fn draw_entry_wipe_overlay(&self, fb: &mut FrameBuffer) {
        self.draw_entry_wipe(fb);
    }

    /// Populate template bindings for a custom `BattleHud.gui` layout.
    pub(crate) fn hud_context_bindings(&self, ctx: &mut DataContext) {
        let phase_str = match &self.phase {
            Phase::Root => "root",
            Phase::Skills => "skills",
            Phase::Party => "party",
            Phase::Items => "items",
            Phase::ItemTarget { .. } => "item_target",
            Phase::ForcedSwitch => "forced_switch",
            Phase::Narrate { .. } => "narrate",
        };
        let in_menu = self.in_menu();
        let prompt = self.command_prompt();
        let message = self.current_line().unwrap_or(prompt);
        ctx.set("phase", DataValue::Str(phase_str.to_string()));
        ctx.set("in_menu", DataValue::Bool(in_menu));
        ctx.set("is_narrating", DataValue::Bool(!in_menu));
        ctx.set("prompt", DataValue::Str(prompt.to_string()));
        ctx.set("message", DataValue::Str(message.to_string()));
        ctx.set("text", DataValue::Str(message.to_string()));
        ctx.set("cursor", DataValue::Int(self.cursor as i64));
        let items: Vec<DataValue> = self
            .menu_items()
            .into_iter()
            .map(DataValue::Str)
            .collect();
        ctx.set("items", DataValue::List(items.clone()));
        ctx.set("menu_items", DataValue::List(items));

        let p = self.player();
        let p_shown_hp = (self.anim.player_disp_hp.round() as u32).min(p.max_hp);
        let p_shown_mp = (self.anim.player_disp_mp.round() as u32).min(p.max_mp);
        let p_hp_pct = if p.max_hp == 0 {
            0
        } else {
            ((u64::from(p_shown_hp) * 100) / u64::from(p.max_hp)).min(100) as i64
        };
        let p_status = p
            .status
            .as_ref()
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        ctx.set("player_name", DataValue::Str(p.name.clone()));
        ctx.set("player_level", DataValue::Int(i64::from(p.level)));
        ctx.set("player_hp", DataValue::Int(i64::from(p_shown_hp)));
        ctx.set("player_max_hp", DataValue::Int(i64::from(p.max_hp)));
        ctx.set("player_hp_pct", DataValue::Int(p_hp_pct));
        ctx.set("player_mp", DataValue::Int(i64::from(p_shown_mp)));
        ctx.set("player_max_mp", DataValue::Int(i64::from(p.max_mp)));
        ctx.set("has_player_status", DataValue::Bool(!p_status.is_empty()));
        ctx.set("player_status", DataValue::Str(p_status));

        let e = &self.enemy;
        let e_shown_hp = (self.anim.enemy_disp_hp.round() as u32).min(e.max_hp);
        let e_hp_pct = if e.max_hp == 0 {
            0
        } else {
            ((u64::from(e_shown_hp) * 100) / u64::from(e.max_hp)).min(100) as i64
        };
        let e_status = e
            .status
            .as_ref()
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        ctx.set("enemy_name", DataValue::Str(e.name.clone()));
        ctx.set("enemy_level", DataValue::Int(i64::from(e.level)));
        ctx.set("enemy_hp", DataValue::Int(i64::from(e_shown_hp)));
        ctx.set("enemy_max_hp", DataValue::Int(i64::from(e.max_hp)));
        ctx.set("enemy_hp_pct", DataValue::Int(e_hp_pct));
        ctx.set("has_enemy_status", DataValue::Bool(!e_status.is_empty()));
        ctx.set("enemy_status", DataValue::Str(e_status));
        ctx.set(
            "enemy_element",
            DataValue::Str(e.element.clone().unwrap_or_default()),
        );
    }

    pub(crate) fn draw_with_cursor_themed(
        &self,
        fb: &mut FrameBuffer,
        retain: bool,
        touch_ui: bool,
        external_panel: bool,
        theme: &UiTheme,
    ) -> Option<ListCursor> {
        let sw = fb.width();
        let sh = fb.height();
        let compact = sw < 240 || sh < 200;
        let dialog_h = (crate::game::dialog_area_for(sw, sh).th * 8).min(sh);
        let avail_h = sh.saturating_sub(dialog_h);
        let horizon = if compact {
            (avail_h * 3 / 5).max(24)
        } else {
            (sh * 130 / 240).max(64)
        };
        // Field backdrop with subtle horizon band.
        fb.fill_rect(0, 0, sw, sh, Rgba::rgb(0x18, 0x18, 0x28));
        fb.fill_rect(0, horizon.saturating_sub(4), sw, 4, Rgba::rgb(0x26, 0x2A, 0x3C));
        fb.fill_rect(0, horizon, sw, sh - horizon, Rgba::rgb(0x20, 0x2A, 0x20));

        let prompt = self.command_prompt();
        let (enemy_spr, player_spr) = if compact {
            let sz = (avail_h / 2).clamp(20, 40) as i32;
            (sz, sz)
        } else {
            (56i32, 64i32)
        };
        let enemy_x = if compact {
            (sw as i32 - enemy_spr - 4).max(0)
        } else if touch_ui && !external_panel {
            sw as i32 - 64
        } else {
            sw as i32 - 92
        };
        let enemy_y = if compact { 4i32 } else { 28i32 };
        let player_x = if compact || (touch_ui && !external_panel) {
            4i32
        } else {
            24i32
        };
        let player_y = if compact {
            (horizon as i32 - player_spr / 2).max(0)
        } else {
            horizon as i32 - 22
        };

        // Keep the fighters in place when commands give way to narration.
        if touch_ui && !external_panel {
            self.draw_combatant_visual(fb, Side::Enemy, &self.enemy, enemy_x, enemy_y, enemy_spr);
            self.draw_combatant_visual(
                fb,
                Side::Player,
                self.player(),
                player_x,
                player_y,
                player_spr,
            );
            self.draw_vfx_and_popups(
                fb,
                (player_x, player_y, player_spr),
                (enemy_x, enemy_y, enemy_spr),
            );
            if self.in_menu() {
                self.draw_touch_status(fb, prompt);
                self.draw_entry_wipe(fb);
                return None;
            }
        } else {
            self.draw_combatant_visual(fb, Side::Enemy, &self.enemy, enemy_x, enemy_y, enemy_spr);
            self.draw_combatant_visual(
                fb,
                Side::Player,
                self.player(),
                player_x,
                player_y,
                player_spr,
            );
            self.draw_vfx_and_popups(
                fb,
                (player_x, player_y, player_spr),
                (enemy_x, enemy_y, enemy_spr),
            );
        }

        if compact {
            // Compact HUD for narrow/short viewports (e.g. 160×144 or 128×96):
            // stack enemy panel (top-left) and player panel (lower-right) strictly
            // within `avail_h` above the dialogue box without horizontal overflow
            // or vertical overlap.
            let panel_h = (avail_h.saturating_sub(4) / 2).clamp(18, 36);
            let enemy_pw = (sw * 3 / 5).clamp(72, sw.saturating_sub(6)).min(sw);
            let enemy_px = 3u32.min(sw.saturating_sub(enemy_pw));
            let enemy_py = 2u32;
            draw_panel_themed(fb, enemy_px, enemy_py, enemy_pw, panel_h, theme);
            let enemy_header = if self.levels.is_some() {
                format!("{} L{}", self.enemy.name, self.enemy.level)
            } else {
                self.enemy.name.clone()
            };
            text(
                fb,
                &enemy_header,
                enemy_px + 4,
                enemy_py + 3,
                theme.panel_ink,
            );
            let e_bar_w = enemy_pw.saturating_sub(10).max(16);
            let e_bar_y = (enemy_py + panel_h.saturating_sub(7)).max(enemy_py + 12);
            draw_bar_animated(
                fb,
                enemy_px + 5,
                e_bar_y,
                e_bar_w,
                4,
                self.anim.enemy_disp_hp,
                self.anim.enemy_trail_hp,
                self.enemy.max_hp,
            );

            let player_pw = (sw * 2 / 3).clamp(76, sw.saturating_sub(6)).min(sw);
            let player_px = sw.saturating_sub(player_pw + 3);
            let player_py = avail_h
                .saturating_sub(panel_h + 2)
                .max(enemy_py + panel_h + 2)
                .min(avail_h.saturating_sub(panel_h));
            draw_panel_themed(fb, player_px, player_py, player_pw, panel_h, theme);
            let shown_hp = (self.anim.player_disp_hp.round() as u32).min(self.player().max_hp);
            let player_header = format!("{} {shown_hp}", self.player().name);
            text(
                fb,
                &player_header,
                player_px + 4,
                player_py + 3,
                theme.panel_ink,
            );
            let p_bar_w = player_pw.saturating_sub(10).max(16);
            let p_bar_y = (player_py + panel_h.saturating_sub(7)).max(player_py + 12);
            draw_bar_animated(
                fb,
                player_px + 5,
                p_bar_y,
                p_bar_w,
                4,
                self.anim.player_disp_hp,
                self.anim.player_trail_hp,
                self.player().max_hp,
            );
        } else {
            let sub_col = if theme.is_custom {
                theme.panel_muted
            } else {
                Rgba::rgb(0x90, 0xA8, 0xC8)
            };
            let hp_num_col = if theme.is_custom {
                theme.panel_muted
            } else {
                Rgba::rgb(0xC8, 0xC8, 0xC8)
            };
            // Enemy panel: name + level/status + element + animated HP bar.
            draw_panel_themed(fb, 8, 8, 184, 46, theme);
            let enemy_header = if self.levels.is_some() {
                format!("{} Lv{}", self.enemy.name, self.enemy.level)
            } else {
                self.enemy.name.clone()
            };
            text(fb, &enemy_header, 16, 14, theme.panel_ink);
            if let Some(st) = &self.enemy.status {
                text(
                    fb,
                    &st.to_ascii_uppercase(),
                    152,
                    14,
                    Rgba::rgb(0xF0, 0x90, 0xD8),
                );
            }
            if let Some(element) = &self.enemy.element {
                text(fb, element, 16, 26, sub_col);
            }
            draw_bar_animated(
                fb,
                80,
                28,
                104,
                6,
                self.anim.enemy_disp_hp,
                self.anim.enemy_trail_hp,
                self.enemy.max_hp,
            );

            // Player panel (the ACTIVE member): name + HP bar + numbers + MP + MP bar.
            let panel_x = sw.saturating_sub(228).max(8);
            let panel_y = sh.saturating_sub(104);
            draw_panel_themed(fb, panel_x, panel_y, 160, 46, theme);
            let player_header = if self.levels.is_some() {
                format!("{} Lv{}", self.player().name, self.player().level)
            } else {
                self.player().name.clone()
            };
            text(
                fb,
                &player_header,
                panel_x + 8,
                panel_y + 6,
                theme.panel_ink,
            );
            if let Some(st) = &self.player().status {
                text(
                    fb,
                    &st.to_ascii_uppercase(),
                    panel_x + 120,
                    panel_y + 6,
                    Rgba::rgb(0xF0, 0x90, 0xD8),
                );
            }
            draw_bar_animated(
                fb,
                panel_x + 8,
                panel_y + 20,
                88,
                6,
                self.anim.player_disp_hp,
                self.anim.player_trail_hp,
                self.player().max_hp,
            );
            let shown_hp = (self.anim.player_disp_hp.round() as u32).min(self.player().max_hp);
            text(
                fb,
                &format!("{}/{}", shown_hp, self.player().max_hp),
                panel_x + 102,
                panel_y + 18,
                hp_num_col,
            );
            let shown_mp = (self.anim.player_disp_mp.round() as u32).min(self.player().max_mp);
            text(
                fb,
                &format!("MP {}/{}", shown_mp, self.player().max_mp),
                panel_x + 8,
                panel_y + 32,
                sub_col,
            );
            if self.player().max_mp > 0 {
                draw_mp_bar(
                    fb,
                    panel_x + 76,
                    panel_y + 35,
                    76,
                    5,
                    self.anim.player_disp_mp,
                    self.player().max_mp,
                );
            }
        }

        if external_panel {
            self.draw_entry_wipe(fb);
            return None;
        }
        // Bottom: the current menu (+prompt) or the current narration line.
        if let Phase::Narrate { lines, .. } = &self.phase {
            if let Some(line) = lines.front() {
                draw_textbox_themed(fb, line, theme);
            }
            self.draw_entry_wipe(fb);
            return None;
        }
        draw_textbox_themed(fb, prompt, theme);
        let cursor = draw_list_themed(
            fb,
            &self.menu_items(),
            self.cursor,
            Placement::AboveDialogue,
            retain,
            theme,
        );
        self.draw_entry_wipe(fb);
        cursor
    }

    fn draw_vfx_and_popups(
        &self,
        fb: &mut FrameBuffer,
        player_slot: (i32, i32, i32),
        enemy_slot: (i32, i32, i32),
    ) {
        if let Some(vfx) = &self.anim.vfx {
            let (sx, sy, sz) = match vfx.target {
                Side::Player => player_slot,
                Side::Enemy => enemy_slot,
            };
            draw_element_vfx(fb, vfx, sx + sz / 2, sy + sz / 2, sz);
        }
        for p in &self.anim.popups {
            let (sx, sy, sz) = match p.side {
                Side::Player => player_slot,
                Side::Enemy => enemy_slot,
            };
            let elapsed = p.duration.saturating_sub(p.timer) as i32;
            let rise = (elapsed * 18) / p.duration.max(1) as i32;
            let tw = embedded_font::measure_text(&p.text) as i32;
            let max_tx = (fb.width() as i32 - tw - 2).max(2);
            let max_ty = (fb.height() as i32 - 14).max(2);
            let tx = (sx + sz / 2 - tw / 2).clamp(2, max_tx);
            let ty = (sy + 4 + p.y_bias - rise).clamp(2, max_ty);
            text(fb, &p.text, (tx + 1) as u32, (ty + 1) as u32, Rgba::rgb(0x08, 0x08, 0x10));
            text(fb, &p.text, tx as u32, ty as u32, p.color);
        }
    }

    fn draw_entry_wipe(&self, fb: &mut FrameBuffer) {
        let frames = self.anim.entry_frames;
        if frames == 0 {
            return;
        }
        let sw = fb.width();
        let sh = fb.height();
        if frames >= 15 {
            // Brief bright flash at the moment combat triggers.
            let alpha = ((frames - 14) as u16 * 55).min(220) as u8;
            for y in 0..sh {
                for x in 0..sw {
                    blend_pixel(fb, x, y, Rgba::new(0xF8, 0xF8, 0xFF, alpha));
                }
            }
            return;
        }
        // Horizontal Venetian-blind shutters parting smoothly over frames 14..1.
        let bands = 8u32;
        let band_h = (sh / bands).max(1);
        let closed_h = (band_h * u32::from(frames)) / 14;
        if closed_h > 0 {
            for b in 0..bands {
                let y0 = b * band_h;
                let h = closed_h.min(sh.saturating_sub(y0));
                if h > 0 {
                    fb.fill_rect(0, y0, sw, h, Rgba::rgb(0x08, 0x08, 0x12));
                }
            }
        }
    }

    // Both health bars stay visible below the centered touch commands.
    fn draw_touch_status(&self, fb: &mut FrameBuffer, prompt: &str) {
        let sw = fb.width();
        let sh = fb.height();
        let x = sw.saturating_sub(embedded_font::measure_text(prompt)) / 2;
        text(fb, prompt, x, 6, Rgba::WHITE);
        let player = self.player();
        let stats = format!(
            "HP {}/{}   MP {}/{}",
            player.hp, player.max_hp, player.mp, player.max_mp
        );
        let half_w = sw / 2;
        let y0 = sh.saturating_sub(48);
        for (x, fighter, disp, trail, detail) in [
            (
                0,
                player,
                self.anim.player_disp_hp,
                self.anim.player_trail_hp,
                stats.as_str(),
            ),
            (
                half_w,
                self.enemy(),
                self.anim.enemy_disp_hp,
                self.anim.enemy_trail_hp,
                self.enemy.element.as_deref().unwrap_or(""),
            ),
        ] {
            draw_panel(fb, x, y0, half_w, 48);
            text(fb, &fighter.name, x + 8, y0 + 4, Rgba::WHITE);
            draw_bar_animated(
                fb,
                x + 8,
                y0 + 19,
                half_w.saturating_sub(16),
                6,
                disp,
                trail,
                fighter.max_hp,
            );
            text(fb, detail, x + 8, y0 + 29, Rgba::WHITE);
        }
    }
}

fn tween_bar(disp: &mut f32, trail: &mut f32, trail_hold: &mut u8, target: f32) {
    let diff = target - *disp;
    if diff.abs() <= 0.35 {
        *disp = target;
    } else {
        *disp += diff * 0.25;
    }
    if *trail < *disp {
        *trail = *disp;
        *trail_hold = 0;
    } else if *trail > *disp {
        if *trail_hold > 0 {
            *trail_hold -= 1;
        } else {
            let tdiff = *disp - *trail;
            if tdiff.abs() <= 0.35 {
                *trail = *disp;
            } else {
                *trail += tdiff * 0.16;
            }
        }
    }
}
