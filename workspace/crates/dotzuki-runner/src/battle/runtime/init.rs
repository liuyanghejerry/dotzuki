impl Battle {
    /// A 1v1 battle between two already-built combatants (no RON hooks, no
    /// items — the unit-test shape).
    pub fn new(
        player: Combatant,
        enemy: Combatant,
        chart: TypeChart,
        rng: Box<dyn BattleRng>,
    ) -> Self {
        Self::with_hooks(player, enemy, chart, rng, None)
    }

    /// A battle between two already-built combatants, with the RON hook
    /// state when the project compiled one.
    pub fn with_hooks(
        player: Combatant,
        enemy: Combatant,
        chart: TypeChart,
        rng: Box<dyn BattleRng>,
        hooks: Option<HookState>,
    ) -> Self {
        Self::full(
            vec![player],
            0,
            enemy,
            Vec::new(),
            HashMap::new(),
            chart,
            rng,
            hooks,
        )
    }

    /// The full constructor: the party + its active member, the enemy, the
    /// usable items and the inventory counts.
    #[allow(clippy::too_many_arguments)]
    pub fn full(
        party: Vec<Combatant>,
        active: usize,
        enemy: Combatant,
        items: Vec<BattleItem>,
        inventory: HashMap<String, u32>,
        chart: TypeChart,
        rng: Box<dyn BattleRng>,
        hooks: Option<HookState>,
    ) -> Self {
        let p_hp = party.get(active).map_or(0.0, |c| c.hp as f32);
        let p_mp = party.get(active).map_or(0.0, |c| c.mp as f32);
        let p_id = party.get(active).map(|c| c.id.clone()).unwrap_or_default();
        let e_hp = enemy.hp as f32;
        let e_id = enemy.id.clone();
        Self {
            party,
            active,
            enemy,
            enemies: VecDeque::new(),
            trainer: false,
            trainer_money: 0,
            encounter_music: None,
            exp_pool: 0,
            currency: "G".to_string(),
            items,
            inventory,
            chart,
            rng,
            hooks,
            levels: None,
            lang: "en".to_string(),
            weather: None,
            phase: Phase::Root,
            cursor: 0,
            outcome: None,
            pending_enemy: None,
            log: Vec::new(),
            anim: BattleAnimState {
                shown_player_id: p_id,
                shown_enemy_id: e_id,
                player_disp_hp: p_hp,
                player_trail_hp: p_hp,
                player_disp_mp: p_mp,
                enemy_disp_hp: e_hp,
                enemy_trail_hp: e_hp,
                ..BattleAnimState::default()
            },
            sfx_queue: BattleSfxQueue::default(),
        }
    }

    /// Whether any active/party or enemy combatant uses a custom decoded battle sprite PNG.
    pub fn has_custom_sprites(&self) -> bool {
        self.party.iter().any(|c| c.sprite.is_some())
            || self.enemy.sprite.is_some()
            || self.enemies.iter().any(|c| c.sprite.is_some())
    }

    /// Arm the overworld → battle shutter/flash entry transition.
    pub fn start_entry_transition(&mut self) {
        self.anim.entry_frames = 18;
    }

    /// Set optional per-encounter BGM track id.
    pub fn set_encounter_music(&mut self, music: Option<String>) {
        self.encounter_music = music;
    }

    /// Optional per-encounter BGM track id (`"music"` on the encounter record).
    pub fn encounter_music(&self) -> Option<&str> {
        self.encounter_music.as_deref()
    }

    /// Discard queued SFX cues without allocating (used when audio library is empty).
    #[inline]
    pub(crate) fn clear_sfx(&mut self) {
        self.sfx_queue.clear();
    }

    /// Drain one-shot SFX cues emitted since the previous frame.
    pub fn take_sfx(&mut self) -> Vec<&'static str> {
        self.sfx_queue.take_vec()
    }

    /// Whether the battle is currently narrating victory/EXP rewards.
    pub fn is_victory_narration(&self) -> bool {
        matches!(
            self.phase,
            Phase::Narrate {
                after: After::End(BattleOutcome::Win),
                ..
            }
        )
    }

    /// Whether any non-blocking battle animation (entry wipe, HP/MP tween,
    /// hit flash/shake, lunge, elemental VFX, floating numbers, or multi-frame
    /// idle sprite) is currently active so retained rendering keeps redrawing.
    pub fn is_animating(&self) -> bool {
        let p = self.player();
        let hp_moving = (self.anim.player_disp_hp - p.hp as f32).abs() > 0.1
            || (self.anim.player_trail_hp - p.hp as f32).abs() > 0.1
            || (self.anim.player_disp_mp - p.mp as f32).abs() > 0.1
            || (self.anim.enemy_disp_hp - self.enemy.hp as f32).abs() > 0.1
            || (self.anim.enemy_trail_hp - self.enemy.hp as f32).abs() > 0.1;
        let multi_frame_sprite = p.sprite.as_ref().is_some_and(|s| s.frame_count > 1)
            || self.enemy.sprite.as_ref().is_some_and(|s| s.frame_count > 1);
        self.anim.entry_frames > 0
            || hp_moving
            || self.anim.hit_fx.is_some()
            || self.anim.lunge_fx.is_some()
            || self.anim.vfx.is_some()
            || !self.anim.popups.is_empty()
            || multi_frame_sprite
    }

    /// Current tweened HP value shown on the HUD for `side` (tests / introspection).
    pub fn displayed_hp(&self, side: Side) -> f32 {
        match side {
            Side::Player => self.anim.player_disp_hp,
            Side::Enemy => self.anim.enemy_disp_hp,
        }
    }

    /// Current active elemental VFX kind, if one is mid-animation (tests).
    pub fn active_vfx(&self) -> Option<VfxKind> {
        self.anim.vfx.as_ref().map(|v| v.kind)
    }

    /// Side currently performing an attack lunge animation, if any (tests).
    pub fn active_lunge_side(&self) -> Option<Side> {
        self.anim.lunge_fx.as_ref().map(|l| l.side)
    }

    /// Side currently flashing/shaking from a landed hit, if any (tests).
    pub fn active_hit_side(&self) -> Option<Side> {
        self.anim.hit_fx.as_ref().map(|h| h.side)
    }

    /// Whether any UI/combat SFX cues are currently queued to play.
    #[inline]
    pub fn has_pending_sfx(&self) -> bool {
        !self.sfx_queue.is_empty()
    }

    /// Remaining entry transition frames (`0` once finished).
    pub fn entry_transition_frames(&self) -> u8 {
        self.anim.entry_frames
    }

    fn tick_animations(&mut self) {
        self.anim.tick = self.anim.tick.wrapping_add(1);
        if self.anim.entry_frames > 0 {
            self.anim.entry_frames -= 1;
        }
        // Snap bars if the active combatant on either side changed (switch / send_out).
        let p_hp = self.party[self.active].hp as f32;
        let p_mp = self.party[self.active].mp as f32;
        if self.anim.shown_player_id != self.party[self.active].id {
            self.anim
                .shown_player_id
                .clone_from(&self.party[self.active].id);
            self.anim.player_disp_hp = p_hp;
            self.anim.player_trail_hp = p_hp;
            self.anim.player_trail_hold = 0;
            self.anim.player_disp_mp = p_mp;
        } else {
            tween_bar(
                &mut self.anim.player_disp_hp,
                &mut self.anim.player_trail_hp,
                &mut self.anim.player_trail_hold,
                p_hp,
            );
            let mp_diff = p_mp - self.anim.player_disp_mp;
            if mp_diff.abs() <= 0.35 {
                self.anim.player_disp_mp = p_mp;
            } else {
                self.anim.player_disp_mp += mp_diff * 0.25;
            }
        }

        let e_hp = self.enemy.hp as f32;
        if self.anim.shown_enemy_id != self.enemy.id {
            self.anim.shown_enemy_id.clone_from(&self.enemy.id);
            self.anim.enemy_disp_hp = e_hp;
            self.anim.enemy_trail_hp = e_hp;
            self.anim.enemy_trail_hold = 0;
        } else {
            tween_bar(
                &mut self.anim.enemy_disp_hp,
                &mut self.anim.enemy_trail_hp,
                &mut self.anim.enemy_trail_hold,
                e_hp,
            );
        }

        if let Some(hit) = &mut self.anim.hit_fx {
            hit.timer = hit.timer.saturating_sub(1);
            if hit.timer == 0 {
                self.anim.hit_fx = None;
            }
        }
        if let Some(lunge) = &mut self.anim.lunge_fx {
            lunge.timer = lunge.timer.saturating_sub(1);
            if lunge.timer == 0 {
                self.anim.lunge_fx = None;
            }
        }
        if let Some(vfx) = &mut self.anim.vfx {
            vfx.timer = vfx.timer.saturating_sub(1);
            if vfx.timer == 0 {
                self.anim.vfx = None;
            }
        }
        if !self.anim.popups.is_empty() {
            self.anim.popups.retain_mut(|p| {
                p.timer = p.timer.saturating_sub(1);
                p.timer > 0
            });
        }
    }

    fn spawn_popup(&mut self, side: Side, text: String, color: Rgba, y_bias: i32) {
        self.anim.popups.push(PopupFx {
            side,
            text,
            color,
            timer: 28,
            duration: 28,
            y_bias,
        });
    }

    fn apply_queued_fx(&mut self, fx: QueuedBattleFx) {
        match fx {
            QueuedBattleFx::Attack {
                attacker,
                target,
                vfx_kind,
                damage,
                crit,
                effectiveness,
            } => {
                self.anim.lunge_fx = Some(LungeFx {
                    side: attacker,
                    timer: 12,
                });
                self.anim.vfx = Some(ElementVfx {
                    kind: vfx_kind,
                    target,
                    timer: 18,
                    duration: 18,
                });
                if let Some(dmg) = damage {
                    self.anim.hit_fx = Some(HitFx {
                        side: target,
                        timer: 16,
                    });
                    match target {
                        Side::Player => self.anim.player_trail_hold = 10,
                        Side::Enemy => self.anim.enemy_trail_hold = 10,
                    }
                    self.sfx_queue.push("hit");
                    self.spawn_popup(
                        target,
                        format!("-{dmg}"),
                        if crit {
                            Rgba::rgb(0xFF, 0xE0, 0x48)
                        } else {
                            Rgba::rgb(0xFF, 0x68, 0x60)
                        },
                        0,
                    );
                    if crit {
                        self.spawn_popup(
                            target,
                            "CRIT!".to_string(),
                            Rgba::rgb(0xFF, 0xE8, 0x58),
                            -12,
                        );
                    } else if effectiveness > 0 {
                        self.spawn_popup(
                            target,
                            "SUPER!".to_string(),
                            Rgba::rgb(0xFF, 0xA8, 0x38),
                            -12,
                        );
                    }
                }
            }
            QueuedBattleFx::Heal {
                target,
                amount,
                is_mp,
            } => {
                self.anim.vfx = Some(ElementVfx {
                    kind: VfxKind::Heal,
                    target,
                    timer: 18,
                    duration: 18,
                });
                self.sfx_queue.push("heal");
                if amount > 0 {
                    let (label, color) = if is_mp {
                        (format!("+{amount}MP"), Rgba::rgb(0x68, 0xB8, 0xFF))
                    } else {
                        (format!("+{amount}"), Rgba::rgb(0x58, 0xF0, 0x88))
                    };
                    self.spawn_popup(target, label, color, 0);
                }
            }
        }
    }

    fn enqueue_or_apply_fx(&mut self, fx: QueuedBattleFx) {
        let can_fire_now = self.anim.queued_fx.is_empty()
            && self.anim.action_line_anchor <= self.anim.narrate_line_idx
            && self.anim.vfx.is_none()
            && self.anim.lunge_fx.is_none()
            && self.anim.hit_fx.is_none();
        if can_fire_now {
            self.apply_queued_fx(fx);
        } else {
            self.anim
                .queued_fx
                .push_back((self.anim.action_line_anchor, fx));
        }
    }

    fn drain_ready_queued_fx(&mut self, flush_all: bool) {
        while let Some((trigger_idx, _)) = self.anim.queued_fx.front() {
            if flush_all || *trigger_idx <= self.anim.narrate_line_idx {
                let (_, fx) = self.anim.queued_fx.pop_front().unwrap();
                self.apply_queued_fx(fx);
            } else {
                break;
            }
        }
    }

    fn trigger_attack_fx(
        &mut self,
        attacker: Side,
        target: Side,
        vfx_kind: VfxKind,
        damage: Option<u32>,
        crit: bool,
        effectiveness: i8,
    ) {
        self.enqueue_or_apply_fx(QueuedBattleFx::Attack {
            attacker,
            target,
            vfx_kind,
            damage,
            crit,
            effectiveness,
        });
    }

    fn trigger_heal_fx(&mut self, target: Side, amount: u32, is_mp: bool) {
        self.enqueue_or_apply_fx(QueuedBattleFx::Heal {
            target,
            amount,
            is_mp,
        });
    }

    /// A party with no living member loses before the first frame.
    pub(crate) fn arm_loss(&mut self) {
        self.outcome = Some(BattleOutcome::Lose);
    }

    /// Arm the levels config (v2-c; [`BattleSetup::start_with`] calls this).
    pub fn set_levels(&mut self, levels: Option<LevelsSetup>) {
        self.levels = levels;
    }

    /// Set the narration language (`"en"`/`"zh"`) for the EXP/level-up
    /// lines; the runner passes its `--lang` here.
    pub fn set_lang(&mut self, lang: &str) {
        self.lang = lang.to_string();
    }

    /// Set the currency label for the trainer-money narration (the runner's
    /// `shop.currency`); default "G".
    pub fn set_currency(&mut self, currency: &str) {
        self.currency = currency.to_string();
    }

    /// Arm the enemy party extras (v2-d): the enemies queued behind the
    /// active one plus the trainer flag and the win's money reward
    /// ([`BattleSetup::start_with`] calls this; the plain constructors leave
    /// a single wild enemy).
    pub fn set_enemy_party(&mut self, rest: Vec<Combatant>, trainer: bool, money: u32) {
        self.enemies = rest.into();
        self.trainer = trainer;
        self.trainer_money = money;
    }

    /// Arm the battle-local weather (v2-e): a `kind: Weather` RON record id,
    /// `None` to clear. The runner sets this from a scene's `setWeather` /
    /// `clearWeather` before the battle begins; it is never saved and dies
    /// with the battle.
    pub fn set_weather(&mut self, weather: Option<String>) {
        self.weather = weather;
    }

    /// The armed weather record id, if any (tests, introspection).
    pub fn weather(&self) -> Option<&str> {
        self.weather.as_deref()
    }

    /// Battle-start hook pass (v2-e): narrate the armed weather's intro,
    /// then fire both active combatants' ability `SwitchIn` hooks (player
    /// first). Any produced lines queue as the battle's opening narration;
    /// with nothing to say the battle opens on the root menu exactly as v1.
    /// The runner calls this once per battle, after [`set_weather`]; the
    /// plain constructors leave it to tests. No-op without hooks or once the
    /// battle is already decided.
    pub fn begin(&mut self) {
        if self.outcome.is_some() || self.hooks.is_none() {
            return;
        }
        let mut lines = VecDeque::new();
        if let Some(weather) = self.weather.clone() {
            if self.record_has_hooks(&weather) {
                narrate(
                    &mut self.log,
                    &mut lines,
                    weather_start_line(&self.lang, &weather),
                );
            } else {
                log::warn!("weather '{weather}' names no rules.ron record — ignored");
                self.weather = None;
            }
        }
        for side in [Side::Player, Side::Enemy] {
            self.fire_switch_in(side, &mut lines);
        }
        if !lines.is_empty() {
            self.phase = Phase::Narrate {
                lines,
                after: After::Menu,
            };
        }
    }

    /// Whether any compiled hook is sourced from record `id` (any kind).
    fn record_has_hooks(&self, id: &str) -> bool {
        self.hooks
            .as_ref()
            .is_some_and(|hooks| hooks.rules.record(id).next().is_some())
    }

    /// Fire one side's ability `SwitchIn` hooks (v2-e): at battle start, on a
    /// voluntary/forced switch-in, and when an encounter sends out the next
    /// enemy. An intro line (`"Aria's Intimidate!"`) narrates first when the
    /// ability record subscribes to `SwitchIn`; the state changes ride the
    /// snapshot-diff narration. No-op without an ability or a subscription.
    fn fire_switch_in(&mut self, side: Side, lines: &mut VecDeque<String>) {
        if self.hooks.is_none() {
            return;
        }
        let Some(combatant) = (match side {
            Side::Player => Some(&self.party[self.active]),
            Side::Enemy => Some(&self.enemy),
        }) else {
            return;
        };
        let mut switch_ids: Vec<String> = Vec::new();
        if let Some(ab) = &combatant.ability {
            switch_ids.push(ab.clone());
        }
        for eff in &combatant.passive_effects {
            if !switch_ids.contains(eff) {
                switch_ids.push(eff.clone());
            }
        }
        let name = combatant.name.clone();
        for ability in switch_ids {
            if !self.subscribes(&ability, Event::SwitchIn) {
                continue;
            }
            narrate(
                &mut self.log,
                lines,
                ability_intro_line(&self.lang, &name, &ability),
            );
            let who = HookState::battler_ref(side);
            self.fire_record_synced(&ability, Event::SwitchIn, who, lines, false);
        }
    }

}
