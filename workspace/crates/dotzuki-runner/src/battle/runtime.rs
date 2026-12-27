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
            self.sync_to_mirrors();
            let who = HookState::battler_ref(side);
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            self.fire_record(&ability, Event::SwitchIn, who);
            self.narrate_diffs(&before, lines, false);
            self.sync_from_mirrors();
        }
    }

    // ── introspection (runner, tests) ───────────────────────────────────────

    /// The active player combatant.
    pub fn player(&self) -> &Combatant {
        &self.party[self.active]
    }
    /// The whole party (index 0 fights unless switched).
    pub fn party(&self) -> &[Combatant] {
        &self.party
    }
    /// The active member's index in [`party`](Self::party).
    pub fn active_index(&self) -> usize {
        self.active
    }
    /// The enemy combatant.
    pub fn enemy(&self) -> &Combatant {
        &self.enemy
    }
    /// How many enemies still wait behind the active one (v2-d encounters).
    pub fn enemies_remaining(&self) -> usize {
        self.enemies.len()
    }
    /// Whether this is a trainer battle (Run is blocked).
    pub fn is_trainer(&self) -> bool {
        self.trainer
    }
    /// The money the runner pays the player on a win (0 for wild battles).
    pub fn trainer_money(&self) -> u32 {
        self.trainer_money
    }
    /// The result, once the battle has ended (set when the last narration
    /// line is dismissed).
    pub fn outcome(&self) -> Option<BattleOutcome> {
        self.outcome
    }
    /// The full narration history.
    pub fn log(&self) -> &[String] {
        &self.log
    }
    /// The RON hook state, when this battle compiled one (tests, debug).
    pub fn hooks(&self) -> Option<&HookState> {
        self.hooks.as_ref()
    }
    /// The live inventory (record id → count).
    pub fn inventory(&self) -> &HashMap<String, u32> {
        &self.inventory
    }
    /// The currently stocked battle-usable items in the exact order shown by
    /// `Phase::Items` [`menu_items`](Self::menu_items).
    pub fn usable_battle_items(&self) -> Vec<&BattleItem> {
        self.usable_items()
            .into_iter()
            .map(|i| &self.items[i])
            .collect()
    }
    /// The persistent party state (v2-b) for the runner to keep between
    /// battles: every member's current HP/MP and status — plus level/exp
    /// (v2-c).
    pub fn party_state(&self) -> Vec<PartyMemberState> {
        self.party
            .iter()
            .map(|c| PartyMemberState {
                id: c.id.clone(),
                hp: c.hp,
                mp: c.mp,
                status: c.status.clone(),
                level: c.level,
                level_explicit: c.level_explicit,
                exp: c.exp,
                equipment: c.equipment.clone(),
            })
            .collect()
    }
    /// `true` while a player menu owns input.
    pub fn in_menu(&self) -> bool {
        !matches!(self.phase, Phase::Narrate { .. }) && self.outcome.is_none()
    }
    /// The narration line currently on screen.
    pub fn current_line(&self) -> Option<&str> {
        match &self.phase {
            Phase::Narrate { lines, .. } => lines.front().map(String::as_str),
            _ => None,
        }
    }
    /// The current menu's labels (marked `×` entries are unselectable).
    pub fn menu_items(&self) -> Vec<String> {
        match &self.phase {
            Phase::Root => self.root_items(),
            Phase::Skills => self.skill_items(),
            Phase::Party | Phase::ForcedSwitch => self.party_items(),
            Phase::Items => self.item_items(),
            Phase::ItemTarget { item_idx } => self.item_target_items(*item_idx),
            Phase::Narrate { .. } => Vec::new(),
        }
    }

    /// The root menu (Item only when the project configures usable items;
    /// Run always — v2-d).
    fn root_items(&self) -> Vec<String> {
        let mut items = vec!["Fight".to_string(), "Party".to_string()];
        if !self.items.is_empty() {
            items.push("Item".to_string());
        }
        items.push("Run".to_string());
        items
    }

    /// The skill-menu labels (name + cost; unaffordable entries are marked).
    fn skill_items(&self) -> Vec<String> {
        self.player()
            .skills
            .iter()
            .map(|s| {
                let label = if s.cost > 0 {
                    format!("{} {}MP", s.name, s.cost)
                } else {
                    s.name.clone()
                };
                if s.cost > self.player().mp {
                    format!("× {label}")
                } else {
                    label
                }
            })
            .collect()
    }

    /// The party-list labels (name + HP + status; the active member and
    /// fainted members are marked `×` and cannot be picked).
    fn party_items(&self) -> Vec<String> {
        self.party
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut label = format!("{} {}/{}", c.name, c.hp, c.max_hp);
                if let Some(status) = &c.status {
                    label.push_str(&format!(" ({status})"));
                }
                if i == self.active || c.hp == 0 {
                    format!("× {label}")
                } else {
                    label
                }
            })
            .collect()
    }

    /// The item-list labels (name + count) for items still in the inventory.
    fn item_items(&self) -> Vec<String> {
        self.usable_items()
            .iter()
            .map(|&i| {
                let item = &self.items[i];
                let count = self.inventory.get(&item.id).copied().unwrap_or(0);
                format!("{} ×{count}", item.name)
            })
            .collect()
    }

    /// Whether `item` may target `member` in the battle party target picker.
    fn item_can_target(&self, item: &BattleItem, member: &Combatant) -> bool {
        if item.revive {
            member.hp == 0
        } else {
            member.hp > 0
        }
    }

    /// Default initial cursor index when opening the party target picker for `item`.
    fn default_item_target(&self, item: &BattleItem) -> usize {
        if item.revive {
            return self.first_fainted();
        }
        // Prefer the first living ally who actually benefits from the item,
        // falling back to the active fighter (or first living ally).
        if let Some(idx) = self.party.iter().position(|c| {
            c.hp > 0
                && ((item.heal > 0 && c.hp < c.max_hp)
                    || (item.heal_mp > 0 && c.mp < c.max_mp)
                    || item
                        .cure_status
                        .as_ref()
                        .is_some_and(|cure| cure.matches(c.status.as_deref())))
        }) {
            return idx;
        }
        if self.party.get(self.active).is_some_and(|c| c.hp > 0) {
            self.active
        } else {
            self.party.iter().position(|c| c.hp > 0).unwrap_or(0)
        }
    }

    /// The target-list labels for a battle item (revive items highlight fainted
    /// allies; HP/MP/cure items highlight living allies and show relevant pools).
    fn item_target_items(&self, item_idx: usize) -> Vec<String> {
        let Some(item) = self.items.get(item_idx) else {
            return Vec::new();
        };
        self.party
            .iter()
            .map(|c| {
                let mut label = format!("{} {}/{}", c.name, c.hp, c.max_hp);
                if item.heal_mp > 0 && c.max_mp > 0 {
                    label.push_str(&format!(" {}MP", c.mp));
                }
                if let Some(st) = &c.status {
                    label.push_str(&format!(" ({st})"));
                }
                if self.item_can_target(item, c) {
                    label
                } else {
                    format!("× {label}")
                }
            })
            .collect()
    }

    /// The first fainted party index a revive item may target.
    fn first_fainted(&self) -> usize {
        self.party.iter().position(|c| c.hp == 0).unwrap_or(0)
    }

    /// Indexes into `items` of the items with a positive inventory count.
    fn usable_items(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.inventory.get(&item.id).copied().unwrap_or(0) > 0)
            .map(|(i, _)| i)
            .collect()
    }

    /// The first party index a switch may target (living, not active).
    fn first_switchable(&self) -> usize {
        self.party
            .iter()
            .enumerate()
            .position(|(i, c)| i != self.active && c.hp > 0)
            .unwrap_or(0)
    }

    /// Move a cursor over `n` entries with Up/Down.
    fn move_cursor(&mut self, input: &InputState, n: usize) {
        let n = n.max(1);
        if input.is_just_pressed(GbButton::Up) {
            self.cursor = (self.cursor + n - 1) % n;
            if n > 1 {
                self.sfx_queue.push("cursor");
            }
        } else if input.is_just_pressed(GbButton::Down) {
            self.cursor = (self.cursor + 1) % n;
            if n > 1 {
                self.sfx_queue.push("cursor");
            }
        }
    }

    // ── per-frame update ────────────────────────────────────────────────────

    /// Advance the battle one frame: menu cursor / confirm / cancel, or
    /// narration paging. Sets [`outcome`](Self::outcome) when the battle
    /// resolves.
    pub fn update(&mut self, input: &InputState) {
        self.tick_animations();
        match std::mem::replace(&mut self.phase, Phase::Root) {
            Phase::Root => {
                let n = if self.items.is_empty() { 3 } else { 4 };
                self.move_cursor(input, n);
                if input.is_just_pressed(GbButton::A) {
                    self.sfx_queue.push("confirm");
                    if self.cursor == n - 1 {
                        // The last entry is always Run (v2-d).
                        self.try_run();
                        return;
                    }
                    self.phase = match self.cursor {
                        0 => Phase::Skills,
                        1 => {
                            self.cursor = self.first_switchable();
                            Phase::Party
                        }
                        _ => Phase::Items,
                    };
                    if !matches!(self.phase, Phase::Party) {
                        self.cursor = 0;
                    }
                }
            }
            Phase::Skills => {
                if input.is_just_pressed(GbButton::B) {
                    self.sfx_queue.push("cancel");
                    self.phase = Phase::Root;
                    self.cursor = 0;
                    return;
                }
                let n = self.player().skills.len();
                self.move_cursor(input, n);
                if input.is_just_pressed(GbButton::A) {
                    // Unaffordable skills are unselectable.
                    if self.player().skills[self.cursor].cost <= self.player().mp {
                        self.sfx_queue.push("confirm");
                        let pick = self.cursor;
                        self.execute_round(pick);
                        return;
                    }
                }
                self.phase = Phase::Skills;
            }
            Phase::Party => {
                if input.is_just_pressed(GbButton::B) {
                    self.sfx_queue.push("cancel");
                    self.phase = Phase::Root;
                    self.cursor = 0;
                    return;
                }
                let n = self.party.len();
                self.move_cursor(input, n);
                if input.is_just_pressed(GbButton::A) && self.switch_legal(self.cursor) {
                    self.sfx_queue.push("confirm");
                    let pick = self.cursor;
                    self.execute_switch_round(pick);
                    return;
                }
                self.phase = Phase::Party;
            }
            Phase::Items => {
                if input.is_just_pressed(GbButton::B) {
                    self.sfx_queue.push("cancel");
                    self.phase = Phase::Root;
                    self.cursor = 0;
                    return;
                }
                let usable = self.usable_items();
                let n = usable.len();
                self.move_cursor(input, n);
                if input.is_just_pressed(GbButton::A) && n > 0 {
                    let pick = self.cursor;
                    let item_idx = usable[pick];
                    if self.items[item_idx].revive {
                        if self.party.iter().any(|c| c.hp == 0) {
                            self.sfx_queue.push("confirm");
                            self.cursor = self.first_fainted();
                            self.phase = Phase::ItemTarget { item_idx };
                        } else {
                            self.sfx_queue.push("cancel");
                            let line = if self.lang == "zh" {
                                "没有任何效果。".to_string()
                            } else {
                                "It won't have any effect.".to_string()
                            };
                            let mut lines = VecDeque::new();
                            narrate(&mut self.log, &mut lines, line);
                            self.phase = Phase::Narrate {
                                lines,
                                after: After::Menu,
                            };
                        }
                        return;
                    }
                    // Multi-member party: open party target picker so healing,
                    // MP restore, and cure items can target any living ally!
                    if self.party.len() > 1 {
                        self.sfx_queue.push("confirm");
                        self.cursor = self.default_item_target(&self.items[item_idx]);
                        self.phase = Phase::ItemTarget { item_idx };
                        return;
                    }
                    self.sfx_queue.push("confirm");
                    self.execute_item_round(pick);
                    return;
                }
                self.phase = Phase::Items;
            }
            Phase::ItemTarget { item_idx } => {
                if input.is_just_pressed(GbButton::B) {
                    self.sfx_queue.push("cancel");
                    self.phase = Phase::Items;
                    self.cursor = 0;
                    return;
                }
                let n = self.party.len();
                self.move_cursor(input, n);
                let legal = self
                    .items
                    .get(item_idx)
                    .zip(self.party.get(self.cursor))
                    .is_some_and(|(it, c)| self.item_can_target(it, c));
                if input.is_just_pressed(GbButton::A) && legal {
                    self.sfx_queue.push("confirm");
                    let target = self.cursor;
                    let item = self.items[item_idx].clone();
                    self.play_round(
                        FirstMover::Player,
                        Some(RoundAction::TargetedItem(item, target)),
                        Some(RoundAction::EnemyChoice),
                    );
                    return;
                }
                self.phase = Phase::ItemTarget { item_idx };
            }
            Phase::ForcedSwitch => {
                let n = self.party.len();
                self.move_cursor(input, n);
                if input.is_just_pressed(GbButton::A) && self.switch_legal(self.cursor) {
                    self.sfx_queue.push("confirm");
                    let pick = self.cursor;
                    self.forced_switch_to(pick);
                    return;
                }
                self.phase = Phase::ForcedSwitch;
            }
            Phase::Narrate { mut lines, after } => {
                if input.is_just_pressed(GbButton::A) {
                    self.sfx_queue.push("confirm");
                    lines.pop_front();
                    self.anim.narrate_line_idx = self.anim.narrate_line_idx.saturating_add(1);
                    self.drain_ready_queued_fx(lines.is_empty());
                }
                if lines.is_empty() && input.is_just_pressed(GbButton::A) {
                    // Once opening narration has been dismissed into an interactive
                    // command menu, snap any remaining entry-wipe frames so retained
                    // menu cursor blits can take over immediately.
                    self.anim.entry_frames = 0;
                    match after {
                        After::Menu => {
                            self.phase = Phase::Root;
                            self.cursor = 0;
                        }
                        After::ForcedSwitch => {
                            self.cursor = self.first_switchable();
                            self.phase = Phase::ForcedSwitch;
                        }
                        After::End(o) => self.outcome = Some(o),
                    }
                } else {
                    self.phase = Phase::Narrate { lines, after };
                }
            }
        }
    }

    /// Whether party index `idx` is a legal switch target (living, not the
    /// active member).
    fn switch_legal(&self, idx: usize) -> bool {
        idx != self.active && self.party.get(idx).is_some_and(|c| c.hp > 0)
    }

    /// The Run root entry (v2-d): a wild battle ends on the spot with the
    /// `"run"` outcome (no EXP/money; the party state carries over); a
    /// trainer battle REFUSES — the line narrates and the turn is NOT
    /// consumed (back to the root menu).
    fn try_run(&mut self) {
        self.play_round(FirstMover::Player, Some(RoundAction::Run), None);
    }

    fn execute_round(&mut self, player_pick: usize) {
        let first = if self.player().eff_speed() >= self.enemy.eff_speed() {
            FirstMover::Player
        } else {
            FirstMover::Opponent
        };
        self.play_round(
            first,
            Some(RoundAction::Skill(
                self.player().skills[player_pick].clone(),
            )),
            Some(RoundAction::Skill(ai_pick(
                &self.enemy,
                self.player(),
                &self.chart,
            ))),
        );
    }

    fn play_round(
        &mut self,
        first: FirstMover,
        player: Option<RoundAction>,
        enemy: Option<RoundAction>,
    ) {
        self.anim.queued_fx.clear();
        self.anim.action_line_anchor = 0;
        self.anim.narrate_line_idx = 0;
        self.anim.hit_fx = None;
        self.anim.lunge_fx = None;
        self.anim.vfx = None;
        let mut lines = VecDeque::new();
        let after = self.drive_round(first, player, enemy, &mut lines);
        self.drain_ready_queued_fx(lines.is_empty());
        self.phase = Phase::Narrate { lines, after };
    }

    fn drive_round(
        &mut self,
        first: FirstMover,
        player: Option<RoundAction>,
        enemy: Option<RoundAction>,
        lines: &mut VecDeque<String>,
    ) -> After {
        let mut last_existing_effect = None;
        let result = StackDriver::drive_turn(first, [player, enemy], |actor, phase, action| {
            let side = if actor == BattlerRef::PLAYER {
                Side::Player
            } else {
                Side::Enemy
            };
            if phase == TurnPhase::Action {
                last_existing_effect = self
                    .hooks
                    .as_ref()
                    .and_then(|h| h.effects.last().map(|e| e.id));
            }
            match (phase, action) {
                (TurnPhase::Action, RoundAction::Skill(skill)) => self.perform(side, skill, lines),
                (TurnPhase::Action, RoundAction::EnemyChoice) => {
                    let pick = ai_pick(&self.enemy, self.player(), &self.chart);
                    self.perform(side, &pick, lines)
                }
                (TurnPhase::Residual, RoundAction::Skill(_) | RoundAction::EnemyChoice) => {
                    self.residual(side, last_existing_effect, lines)
                }
                (TurnPhase::Action, RoundAction::Switch(idx)) => {
                    if self.player().hp > 0 {
                        let name = self.player().name.clone();
                        narrate(&mut self.log, lines, format!("Come back, {name}!"));
                    }
                    self.switch_to(*idx, lines);
                }
                (TurnPhase::Action, RoundAction::Item(item)) => {
                    self.use_item_on(self.active, item, lines)
                }
                (TurnPhase::Action, RoundAction::TargetedItem(item, idx)) => {
                    self.use_item_on(*idx, item, lines)
                }
                (TurnPhase::Action, RoundAction::Run) => {
                    let (line, after) = if self.trainer {
                        (run_blocked_line(&self.lang), After::Menu)
                    } else {
                        (run_safe_line(&self.lang), After::End(BattleOutcome::Run))
                    };
                    narrate(&mut self.log, lines, line);
                    return ControlFlow::Break(after);
                }
                (TurnPhase::Residual, _) => return ControlFlow::Continue(()),
            }
            match self.faint_flow(lines) {
                FaintFlow::Continue => ControlFlow::Continue(()),
                FaintFlow::SentOut => ControlFlow::Break(After::Menu),
                FaintFlow::Switch => ControlFlow::Break(After::ForcedSwitch),
                FaintFlow::End(outcome) => ControlFlow::Break(After::End(outcome)),
            }
        });
        match result {
            ControlFlow::Continue(()) => After::Menu,
            ControlFlow::Break((after, pending)) => {
                if let (After::ForcedSwitch, Some((BattlerRef::OPPONENT, action))) =
                    (after, pending)
                {
                    self.pending_enemy = Some(action);
                }
                after
            }
        }
    }

    /// The faint check after an action or residual: narrates the faint and
    /// decides what follows — the next queued enemy (v2-d), a forced
    /// replacement while the party has living members, else the win/lose
    /// ending.
    fn faint_flow(&mut self, lines: &mut VecDeque<String>) -> FaintFlow {
        if self.enemy.hp == 0 {
            narrate(
                &mut self.log,
                lines,
                format!("{} fainted!", self.enemy.name),
            );
            // v2-d: the EXP of every defeated enemy accumulates into the
            // end-of-battle award.
            self.exp_pool = self.exp_pool.saturating_add(self.enemy.exp_reward);
            if let Some(next) = self.enemies.pop_front() {
                self.send_out(next, lines);
                return FaintFlow::SentOut;
            }
            narrate(&mut self.log, lines, "You won the battle!".to_string());
            self.award_exp(lines);
            self.award_trainer_money(lines);
            FaintFlow::End(BattleOutcome::Win)
        } else if self.player().hp == 0 {
            let name = self.player().name.clone();
            narrate(&mut self.log, lines, format!("{name} fainted!"));
            if self.party.iter().any(|c| c.hp > 0) {
                FaintFlow::Switch
            } else {
                narrate(&mut self.log, lines, "You lost the battle…".to_string());
                FaintFlow::End(BattleOutcome::Lose)
            }
        } else {
            FaintFlow::Continue
        }
    }

    /// Send out the next queued enemy (v2-d): a fresh combatant (its own
    /// stats/level, no status); the RON opponent mirror is rebuilt and the
    /// old enemy's volatiles drop. The round then ends (the replacement
    /// never acts the turn it comes in).
    fn send_out(&mut self, next: Combatant, lines: &mut VecDeque<String>) {
        self.enemy = next;
        if let Some(hooks) = &mut self.hooks {
            hooks.state.opponent_battlers[0] = hooks::mirror_of(
                &self.enemy,
                &hooks.rules.compiled().stats,
                &hooks.rules.status_names,
                hooks.rules.has_resource,
            );
            let enemy_ref = HookState::battler_ref(Side::Enemy);
            hooks.effects.retain(|e| e.host != enemy_ref);
        }
        let name = self.enemy.name.clone();
        narrate(&mut self.log, lines, sent_out_line(&self.lang, &name));
        // The incoming enemy's ability fires on switch-in (v2-e).
        self.fire_switch_in(Side::Enemy, lines);
    }

    /// The EXP award on a win (v2-c): every NON-fainted party member gains
    /// the SUM of every defeated enemy's `expField` value (v2-d; a wild
    /// battle's single enemy, identical to v1), then levels up while
    /// its progress covers the curve (`exp_to_next(L) = base × L^exponent`,
    /// capped at `maxLevel`), each level-up recomputing its stats and
    /// healing the max-HP/MP deltas. No `levels` block ⇒ nothing happens
    /// (v1 behavior, byte-for-byte).
    fn award_exp(&mut self, lines: &mut VecDeque<String>) {
        let Some(levels) = self.levels.clone() else {
            return;
        };
        let reward = self.exp_pool;
        let lang = self.lang.clone();
        let mut leveled_any = false;
        for i in 0..self.party.len() {
            if self.party[i].hp == 0 {
                continue; // fainted members gain nothing
            }
            let name = self.party[i].name.clone();
            narrate(&mut self.log, lines, gained_exp_line(&lang, &name, reward));
            let c = &mut self.party[i];
            c.exp = c.exp.saturating_add(reward);
            loop {
                let need = levels.exp_to_next(c.level);
                if c.exp < need || c.level >= levels.max_level {
                    break;
                }
                c.exp -= need;
                c.level += 1;
                c.recompute_stats(&levels);
                leveled_any = true;
                narrate(&mut self.log, lines, level_up_line(&lang, &name, c.level));
                let unlocked = c.unlock_skills_up_to_level();
                for skill in unlocked {
                    narrate(&mut self.log, lines, learned_skill_line(&lang, &name, &skill.name));
                }
            }
        }
        if leveled_any {
            self.sfx_queue.push("level_up");
        }
    }

    /// The trainer-money narration on a win (v2-d): the runner reads
    /// [`trainer_money`](Self::trainer_money) and pays it when the battle
    /// ends in a win; here we only narrate. Wild battles award nothing.
    fn award_trainer_money(&mut self, lines: &mut VecDeque<String>) {
        if self.trainer_money > 0 {
            let line = trainer_money_line(&self.lang, self.trainer_money, &self.currency);
            narrate(&mut self.log, lines, line);
        }
    }

    /// A voluntary switch (the Party menu): costs the player's turn — the
    /// enemy acts after the new member comes in.
    fn execute_switch_round(&mut self, idx: usize) {
        self.play_round(
            FirstMover::Player,
            Some(RoundAction::Switch(idx)),
            Some(RoundAction::EnemyChoice),
        );
    }

    /// An item use (the Item menu): heals the active member (capped at max),
    /// decrements the inventory, and costs the player's turn.
    fn execute_item_round(&mut self, pick: usize) {
        let usable = self.usable_items();
        let Some(&item_idx) = usable.get(pick) else {
            return;
        };
        let item = self.items[item_idx].clone();
        self.play_round(
            FirstMover::Player,
            Some(RoundAction::Item(item)),
            Some(RoundAction::EnemyChoice),
        );
    }

    /// Override the active enemy's level (`startWildBattle(species, level)`),
    /// recomputing grown stats when a `levels` block is configured, rebuilding
    /// the enemy's skill list from its base record + `learnset` up to `level`,
    /// and syncing the RON opponent mirror.
    pub fn override_enemy_level(&mut self, level: u8) {
        if level == 0 {
            return;
        }
        self.enemy.level = level;
        if let Some(levels) = &self.levels {
            self.enemy.recompute_stats(levels);
            self.enemy.hp = self.enemy.max_hp;
            self.enemy.mp = self.enemy.max_mp;
        }
        self.enemy.rebuild_skills_for_level();
        self.anim.enemy_disp_hp = self.enemy.hp as f32;
        self.anim.enemy_trail_hp = self.enemy.hp as f32;
        if let Some(hooks) = &mut self.hooks {
            hooks.state.opponent_battlers[0] = hooks::mirror_of(
                &self.enemy,
                &hooks.rules.compiled().stats,
                &hooks.rules.status_names,
                hooks.rules.has_resource,
            );
        }
    }

    fn use_item_on(&mut self, target_idx: usize, item: &BattleItem, lines: &mut VecDeque<String>) {
        self.anim.action_line_anchor = lines.len();
        if let Some(count) = self.inventory.get_mut(&item.id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.inventory.remove(&item.id);
            }
        }
        let user_name = self.player().name.clone();
        narrate(
            &mut self.log,
            lines,
            format!("{user_name} used {}!", item.name),
        );

        let Some(target) = self.party.get_mut(target_idx) else {
            return;
        };
        let target_name = target.name.clone();

        if item.revive {
            if target.hp == 0 {
                let hp = if item.revive_hp > 0 {
                    item.revive_hp.min(target.max_hp)
                } else {
                    (target.max_hp / 2).max(1)
                };
                target.hp = hp;
                target.status = None;
                let line = if self.lang == "zh" {
                    format!("{target_name} 复苏了（{hp} HP）！")
                } else {
                    format!("{target_name} was revived ({hp} HP)!")
                };
                narrate(&mut self.log, lines, line);
                if target_idx == self.active {
                    self.trigger_heal_fx(Side::Player, hp, false);
                } else {
                    self.sfx_queue.push("heal");
                }
            } else {
                let line = if self.lang == "zh" {
                    "没有任何效果。".to_string()
                } else {
                    "It won't have any effect.".to_string()
                };
                narrate(&mut self.log, lines, line);
            }
        } else {
            let mut any_effect = false;
            let mut healed_hp_delta = 0u32;
            let mut healed_mp_delta = 0u32;
            if item.heal > 0 {
                let before = target.hp;
                let healed = before.saturating_add(item.heal).min(target.max_hp);
                target.hp = healed;
                healed_hp_delta = healed - before;
                narrate(
                    &mut self.log,
                    lines,
                    format!("{target_name} recovered {} HP!", healed - before),
                );
                any_effect = true;
            }
            if item.heal_mp > 0 {
                let before_mp = target.mp;
                let healed_mp = before_mp.saturating_add(item.heal_mp).min(target.max_mp);
                target.mp = healed_mp;
                healed_mp_delta = healed_mp - before_mp;
                let line = if self.lang == "zh" {
                    format!("{target_name} 恢复了 {} 点 MP！", healed_mp - before_mp)
                } else {
                    format!("{target_name} recovered {} MP!", healed_mp - before_mp)
                };
                narrate(&mut self.log, lines, line);
                any_effect = true;
            }
            if let Some(cure) = &item.cure_status {
                if cure.matches(target.status.as_deref()) {
                    let cured = target.status.take().unwrap_or_default();
                    let line = if self.lang == "zh" {
                        format!("{target_name} 的 {cured} 状态解除了！")
                    } else {
                        format!("{target_name} was cured of {cured}!")
                    };
                    narrate(&mut self.log, lines, line);
                    any_effect = true;
                }
            }
            if any_effect {
                if target_idx == self.active {
                    if healed_hp_delta > 0 {
                        self.trigger_heal_fx(Side::Player, healed_hp_delta, false);
                    } else if healed_mp_delta > 0 {
                        self.trigger_heal_fx(Side::Player, healed_mp_delta, true);
                    } else {
                        self.trigger_heal_fx(Side::Player, 0, false);
                    }
                } else {
                    self.sfx_queue.push("heal");
                }
            } else {
                let line = if self.lang == "zh" {
                    "没有任何效果。".to_string()
                } else {
                    "It won't have any effect.".to_string()
                };
                narrate(&mut self.log, lines, line);
            }
        }

        if target_idx == self.active {
            self.sync_to_mirrors();
        }
    }

    /// A forced replacement after a faint (a free action): the new member
    /// comes in, then the enemy's deferred action (if any) resolves.
    fn forced_switch_to(&mut self, idx: usize) {
        let enemy = self.pending_enemy.take();
        self.play_round(FirstMover::Player, Some(RoundAction::Switch(idx)), enemy);
    }

    /// Bring party member `idx` in: its stat stages reset (documented), the
    /// RON mirror is re-built from the member's CURRENT state (status
    /// persists with the member), and the old battler's volatiles drop.
    fn switch_to(&mut self, idx: usize, lines: &mut VecDeque<String>) {
        self.active = idx;
        self.party[idx].stages = Stages::default();
        if let Some(hooks) = &mut self.hooks {
            hooks.state.player_battlers[0] = hooks::mirror_of(
                &self.party[idx],
                &hooks.rules.compiled().stats,
                &hooks.rules.status_names,
                hooks.rules.has_resource,
            );
            let player_ref = HookState::battler_ref(Side::Player);
            hooks.effects.retain(|e| e.host != player_ref);
        }
        let name = self.party[idx].name.clone();
        narrate(&mut self.log, lines, format!("Go, {name}!"));
        // The incoming member's ability fires on switch-in (v2-e).
        self.fire_switch_in(Side::Player, lines);
    }

    /// Resolve one action: the MP gate (re-checked), the accuracy roll, then
    /// the skill's effect (damage / heal / stage change), narrating each step.
    /// A RON-taken-over skill runs through the stack interpreter instead
    /// ([`perform_ron`](Self::perform_ron)).
    fn perform(&mut self, side: Side, skill: &Skill, lines: &mut VecDeque<String>) {
        self.anim.action_line_anchor = lines.len();
        let attacker = match side {
            Side::Player => &mut self.party[self.active],
            Side::Enemy => &mut self.enemy,
        };

        // The MP gate is re-checked at resolution time.
        if skill.cost > attacker.mp {
            narrate(
                &mut self.log,
                lines,
                format!("{} tried to use {}!", attacker.name, skill.name),
            );
            narrate(
                &mut self.log,
                lines,
                "But there wasn't enough MP!".to_string(),
            );
            return;
        }
        attacker.mp -= skill.cost;
        narrate(
            &mut self.log,
            lines,
            format!("{} used {}!", attacker.name, skill.name),
        );

        if !accuracy_roll(skill.accuracy, self.rng.as_mut()) {
            narrate(&mut self.log, lines, "But it missed!".to_string());
            self.fire_on_miss_if_any(side, skill, lines);
            return;
        }

        if let Some(hooks) = &self.hooks {
            let (attacker, defender) = match side {
                Side::Player => (self.player(), &self.enemy),
                Side::Enemy => (&self.enemy, self.player()),
            };
            let rules = Arc::clone(&hooks.rules);
            let mut effects = Vec::new();
            if skill.ron {
                effects.extend(
                    rules
                        .record(&skill.id)
                        .filter(|h| h.resolver == ResolverKind::Move),
                );
            }
            for (owner, holder) in [
                (attacker, HookHolder::Attacker),
                (defender, HookHolder::Defender),
            ] {
                if let Some(id) = owner.ability.as_deref() {
                    effects.extend(rules.record(id).filter(|h| {
                        h.resolver == ResolverKind::Ability
                            && h.holder == holder
                            && matches!(
                                h.event,
                                Event::BeforeMove
                                    | Event::ModifyDamage
                                    | Event::Effectiveness
                                    | Event::Damage
                                    | Event::DamagingHit
                                    | Event::AfterMove
                            )
                    }));
                }
                let innate_ability = owner.ability.as_deref();
                let mut passive_ids: Vec<&str> = Vec::new();
                if let Some(held) = owner.held_item.as_deref() {
                    if Some(held) != innate_ability {
                        passive_ids.push(held);
                    }
                }
                for p in &owner.passive_effects {
                    if Some(p.as_str()) != innate_ability && !passive_ids.contains(&p.as_str()) {
                        passive_ids.push(p.as_str());
                    }
                }
                for id in passive_ids {
                    effects.extend(rules.record(id).filter(|h| {
                        matches!(h.resolver, ResolverKind::Item | ResolverKind::Ability)
                            && h.holder == holder
                            && matches!(
                                h.event,
                                Event::BeforeMove
                                    | Event::ModifyDamage
                                    | Event::Effectiveness
                                    | Event::Damage
                                    | Event::DamagingHit
                                    | Event::AfterMove
                            )
                    }));
                }
            }
            if skill.ron || !effects.is_empty() {
                self.perform_ron(side, skill, &effects, lines);
                return;
            }
        }
        self.apply_table_skill(side, skill, lines);
    }

    /// Fire `Event::OnMiss` hooks (move self-crash, miss-reactive passives) when
    /// an action whiffs the accuracy roll. Completely inert (no mirror sync, no
    /// RNG draws) when no participating record subscribes to `Event::OnMiss`.
    fn fire_on_miss_if_any(&mut self, side: Side, skill: &Skill, lines: &mut VecDeque<String>) {
        let Some(hooks) = &self.hooks else { return };
        let (attacker, defender) = match side {
            Side::Player => (self.player(), &self.enemy),
            Side::Enemy => (&self.enemy, self.player()),
        };
        let rules = Arc::clone(&hooks.rules);
        let mut miss_effects = Vec::new();
        if skill.ron {
            miss_effects.extend(
                rules
                    .record(&skill.id)
                    .filter(|h| h.resolver == ResolverKind::Move && h.event == Event::OnMiss),
            );
        }
        for (owner, holder) in [
            (attacker, HookHolder::Attacker),
            (defender, HookHolder::Defender),
        ] {
            if let Some(id) = owner.ability.as_deref() {
                miss_effects.extend(rules.record(id).filter(|h| {
                    h.resolver == ResolverKind::Ability
                        && h.holder == holder
                        && h.event == Event::OnMiss
                }));
            }
            let innate_ability = owner.ability.as_deref();
            let mut passive_ids: Vec<&str> = Vec::new();
            if let Some(held) = owner.held_item.as_deref() {
                if Some(held) != innate_ability {
                    passive_ids.push(held);
                }
            }
            for p in &owner.passive_effects {
                if Some(p.as_str()) != innate_ability && !passive_ids.contains(&p.as_str()) {
                    passive_ids.push(p.as_str());
                }
            }
            for id in passive_ids {
                miss_effects.extend(rules.record(id).filter(|h| {
                    matches!(h.resolver, ResolverKind::Item | ResolverKind::Ability)
                        && h.holder == holder
                        && h.event == Event::OnMiss
                }));
            }
        }
        if miss_effects.is_empty() {
            return;
        }
        let source = HookState::battler_ref(side);
        let target = HookState::battler_ref(match side {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        });
        self.sync_to_mirrors();
        let h = self.hooks.as_mut().unwrap();
        h.mv = Default::default();
        h.mv.move_missed = true;
        let before = snap_mirrors(self.hooks.as_ref().unwrap());
        self.fire(Event::OnMiss, &miss_effects, target, source, RelayVar::Unit);
        self.narrate_diffs(&before, lines, false);
        self.sync_from_mirrors();
    }

    fn apply_table_skill(&mut self, side: Side, skill: &Skill, lines: &mut VecDeque<String>) {
        let target_side = match side {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        };
        let vfx_kind = VfxKind::for_skill(skill);
        match skill.category {
            SkillCategory::Damage => {
                let (eff_atk, eff_def, def_elem) = match side {
                    Side::Player => (
                        self.party[self.active].eff_attack(),
                        self.enemy.eff_defense(),
                        self.enemy.element.clone(),
                    ),
                    Side::Enemy => (
                        self.enemy.eff_attack(),
                        self.party[self.active].eff_defense(),
                        self.party[self.active].element.clone(),
                    ),
                };
                let mult = self
                    .chart
                    .mult(skill.element.as_deref(), def_elem.as_deref());
                let roll = damage_roll(skill.power, eff_atk, eff_def, mult, self.rng.as_mut());
                match target_side {
                    Side::Player => {
                        self.party[self.active].hp =
                            self.party[self.active].hp.saturating_sub(roll.damage);
                    }
                    Side::Enemy => {
                        self.enemy.hp = self.enemy.hp.saturating_sub(roll.damage);
                    }
                }
                let eff_sign = if roll.mult_num > roll.mult_den {
                    1
                } else if roll.mult_num < roll.mult_den {
                    -1
                } else {
                    0
                };
                self.trigger_attack_fx(
                    side,
                    target_side,
                    vfx_kind,
                    Some(roll.damage),
                    roll.crit,
                    eff_sign,
                );
                if roll.crit {
                    narrate(&mut self.log, lines, "Critical hit!".to_string());
                }
                if roll.mult_num > roll.mult_den {
                    narrate(&mut self.log, lines, "It's super effective!".to_string());
                } else if roll.mult_num < roll.mult_den {
                    narrate(&mut self.log, lines, "It's not very effective…".to_string());
                }
                narrate(&mut self.log, lines, format!("{} damage!", roll.damage));
            }
            SkillCategory::Heal => {
                let (name, delta) = {
                    let attacker = match side {
                        Side::Player => &mut self.party[self.active],
                        Side::Enemy => &mut self.enemy,
                    };
                    let before = attacker.hp;
                    attacker.hp = (attacker.hp + skill.power).min(attacker.max_hp);
                    (attacker.name.clone(), attacker.hp - before)
                };
                self.trigger_heal_fx(side, delta, false);
                narrate(
                    &mut self.log,
                    lines,
                    format!("{name} recovered {delta} HP!"),
                );
            }
            SkillCategory::Buff => {
                let name = {
                    let attacker = match side {
                        Side::Player => &mut self.party[self.active],
                        Side::Enemy => &mut self.enemy,
                    };
                    attacker.stages.bump(&skill.stat, 1);
                    attacker.name.clone()
                };
                self.trigger_attack_fx(side, side, VfxKind::Buff, None, false, 0);
                narrate(
                    &mut self.log,
                    lines,
                    format!("{name}'s {} rose!", stat_label(&skill.stat)),
                );
            }
            SkillCategory::Debuff => {
                let name = {
                    let defender = match target_side {
                        Side::Player => &mut self.party[self.active],
                        Side::Enemy => &mut self.enemy,
                    };
                    defender.stages.bump(&skill.stat, -1);
                    defender.name.clone()
                };
                self.trigger_attack_fx(side, target_side, VfxKind::Debuff, None, false, 0);
                narrate(
                    &mut self.log,
                    lines,
                    format!("{name}'s {} fell!", stat_label(&skill.stat)),
                );
            }
        }
    }

    // ── RON effect hooks (v2-a) ─────────────────────────────────────────────

    /// Fire a status, weather, switch-in or held-item residual from a single record.
    fn fire_record(&mut self, id: &str, event: Event, who: BattlerRef) {
        let hooks = self
            .hooks
            .as_ref()
            .expect("record events require hook state");
        let rules = Arc::clone(&hooks.rules);
        let effects: Vec<_> = rules
            .record(id)
            .filter(|hook| hook.event == event)
            .collect();
        self.fire(event, &effects, who, who, RelayVar::Unit);
    }

    /// Enable per-battle rules-interpreter tracing (no TLS or global state).
    pub fn enable_trace(&mut self) {
        if let Some(hooks) = self.hooks.as_mut() {
            hooks.trace = Some(dotzuki_rules::TraceSink::default());
        }
    }

    /// Disable per-battle rules-interpreter tracing and return collected steps.
    pub fn take_trace(&mut self) -> Option<dotzuki_rules::TraceSink> {
        self.hooks.as_mut().and_then(|hooks| hooks.trace.take())
    }

    /// Collect all participating handlers into one ordered relay fold.
    fn fire(
        &mut self,
        event: Event,
        effects: &[&CompiledHook],
        target: BattlerRef,
        source: BattlerRef,
        relay: RelayVar,
    ) -> RelayVar {
        let hooks = self.hooks.as_mut().expect("fire requires hook state");
        let mut adapter = hooks::RngAdapter(self.rng.as_mut());
        let mut ctx = BattleCtx::new(
            &mut hooks.state,
            &mut hooks.effects,
            &mut hooks.mv,
            &mut adapter,
        )
        .with_host(&hooks.rules.host)
        .with_pending_boosts(&mut hooks.pending_boosts);
        if let Some(sink) = hooks.trace.as_mut() {
            ctx = ctx.with_observer(sink);
        }
        let handlers = effects
            .iter()
            .filter(|h| h.event == event)
            .map(|h| {
                let host_who = match h.resolver {
                    ResolverKind::Ability | ResolverKind::Item => match h.holder {
                        HookHolder::Attacker => source,
                        HookHolder::Defender => target,
                    },
                    _ => source,
                };
                CollectedHandler::from_hook(
                    &ctx,
                    h.id,
                    h.effect_type,
                    &h.event_hook(),
                    dotzuki_engine::battle::stack::EffectHost::Battler(host_who),
                    target,
                    source,
                )
            })
            .collect();
        let out = run_event(&mut ctx, handlers, relay, false);
        drop(ctx);
        hooks.pending_boosts.clear();
        out
    }

    /// Copy the live pools (HP/MP/stats/stages/status) into the engine mirrors.
    fn sync_to_mirrors(&mut self) {
        let Some(hooks) = &mut self.hooks else { return };
        let (stat_names, status_names, has_resource) = (
            &hooks.rules.compiled().stats,
            &hooks.rules.status_names,
            hooks.rules.has_resource,
        );
        hooks::sync_to_mirror(
            &self.party[self.active],
            &mut hooks.state.player_battlers[0],
            stat_names,
            status_names,
            has_resource,
        );
        hooks::sync_to_mirror(
            &self.enemy,
            &mut hooks.state.opponent_battlers[0],
            stat_names,
            status_names,
            has_resource,
        );
    }

    /// Copy the pools back from the engine mirrors after a fire.
    fn sync_from_mirrors(&mut self) {
        let Some(hooks) = &mut self.hooks else { return };
        let (stat_names, status_names, has_resource) = (
            &hooks.rules.compiled().stats,
            &hooks.rules.status_names,
            hooks.rules.has_resource,
        );
        hooks::sync_from_mirror(
            &hooks.state.player_battlers[0],
            &mut self.party[self.active],
            stat_names,
            status_names,
            has_resource,
        );
        hooks::sync_from_mirror(
            &hooks.state.opponent_battlers[0],
            &mut self.enemy,
            stat_names,
            status_names,
            has_resource,
        );
    }

    /// Narrate the state changes a fire produced (status inflicted/cured,
    /// stat stages, HP/MP moved) by diffing the mirror snapshots. `residual`
    /// flavors HP loss as the status chip ("… is hurt by poison!").
    fn narrate_diffs(
        &mut self,
        before: &[MirrorSnap; 2],
        lines: &mut VecDeque<String>,
        residual: bool,
    ) {
        let names = [self.player().name.clone(), self.enemy.name.clone()];
        let Some(hooks) = &self.hooks else { return };
        let produced = diff_lines(hooks, before, [&names[0], &names[1]], residual);
        for line in produced {
            narrate(&mut self.log, lines, line);
        }
    }

    /// Resolve a landed skill through the move, ability and held-item hooks.
    fn perform_ron(
        &mut self,
        side: Side,
        skill: &Skill,
        effects: &[&CompiledHook],
        lines: &mut VecDeque<String>,
    ) {
        let (attacker, defender) = match side {
            Side::Player => (self.player(), &self.enemy),
            Side::Enemy => (&self.enemy, self.player()),
        };
        let subscribes = |event| effects.iter().any(|effect| effect.event == event);
        let eff_atk = attacker.eff_attack();
        let eff_def = defender.eff_defense();
        let def_element = defender.element.clone();
        let source = HookState::battler_ref(side);
        let target = HookState::battler_ref(match side {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        });

        self.sync_to_mirrors();

        self.hooks.as_mut().unwrap().mv = Default::default();

        // BeforeMove gate — only when the record subscribes. Relay starts
        // `Bool(true)`; a `Fail` (`VetoIf` / unaffordable `PayResource`)
        // yields `Bool(false)`, a silent veto `Unit`.
        if subscribes(Event::BeforeMove) {
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            let out = self.fire(
                Event::BeforeMove,
                effects,
                target,
                source,
                RelayVar::Bool(true),
            );
            self.narrate_diffs(&before, lines, false);
            match out {
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    self.sync_from_mirrors();
                    return;
                }
                RelayVar::Unit => {
                    self.sync_from_mirrors();
                    return;
                }
                _ => {}
            }
        }

        // When the record subscribes to `Effectiveness` the hooks own the
        // scaling (author `ApplyTypeChart` for the chart); otherwise the v1
        // direct chart application applies in the precompute.
        let has_effectiveness_hooks = subscribes(Event::Effectiveness);

        let deals_damage = if skill.ron {
            skill.power > 0
        } else {
            matches!(skill.category, SkillCategory::Damage)
        };
        if deals_damage {
            let mult = if has_effectiveness_hooks {
                (1, 1)
            } else {
                self.chart
                    .mult(skill.element.as_deref(), def_element.as_deref())
            };
            let roll = damage_roll(skill.power, eff_atk, eff_def, mult, self.rng.as_mut());
            let was_crit = roll.crit;
            let mut eff_sign: i8 = if !has_effectiveness_hooks && roll.mult_num > roll.mult_den {
                1
            } else if !has_effectiveness_hooks && roll.mult_num < roll.mult_den {
                -1
            } else {
                0
            };
            self.hooks.as_mut().unwrap().mv.damage = roll.damage.min(u32::from(u16::MAX)) as u16;
            if roll.crit {
                narrate(&mut self.log, lines, "Critical hit!".to_string());
            }
            if !has_effectiveness_hooks {
                if roll.mult_num > roll.mult_den {
                    narrate(&mut self.log, lines, "It's super effective!".to_string());
                } else if roll.mult_num < roll.mult_den {
                    narrate(&mut self.log, lines, "It's not very effective…".to_string());
                }
            }

            // ModifyDamage fold (ScaleRelay/SetDamage ride here).
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            let in_damage = self.hooks.as_ref().unwrap().mv.damage;
            let out = self.fire(
                Event::ModifyDamage,
                effects,
                target,
                source,
                RelayVar::Damage(in_damage),
            );
            self.narrate_diffs(&before, lines, false);
            match out {
                RelayVar::Damage(d) => self.hooks.as_mut().unwrap().mv.damage = d,
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    self.sync_from_mirrors();
                    return;
                }
                RelayVar::Unit => {
                    self.sync_from_mirrors();
                    return;
                }
                _ => {}
            }

            // Effectiveness fold (ApplyTypeChart; effectiveness narrated from
            // what the fold actually did to the number).
            if has_effectiveness_hooks {
                let before = snap_mirrors(self.hooks.as_ref().unwrap());
                let in_damage = self.hooks.as_ref().unwrap().mv.damage;
                let out = self.fire(
                    Event::Effectiveness,
                    effects,
                    target,
                    source,
                    RelayVar::Damage(in_damage),
                );
                self.narrate_diffs(&before, lines, false);
                match out {
                    RelayVar::Damage(d) => {
                        self.hooks.as_mut().unwrap().mv.damage = d;
                        if d > in_damage {
                            eff_sign = 1;
                            narrate(&mut self.log, lines, "It's super effective!".to_string());
                        } else if d < in_damage {
                            eff_sign = -1;
                            narrate(&mut self.log, lines, "It's not very effective…".to_string());
                        }
                    }
                    RelayVar::Bool(false) => {
                        narrate(&mut self.log, lines, "But it failed!".to_string());
                        self.sync_from_mirrors();
                        return;
                    }
                    RelayVar::Unit => {
                        self.sync_from_mirrors();
                        return;
                    }
                    _ => {}
                }
            }

            // The Damage fold (absorb / floor / veto hooks), then apply.
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            let in_damage = self.hooks.as_ref().unwrap().mv.damage;
            let out = self.fire(
                Event::Damage,
                effects,
                target,
                source,
                RelayVar::Damage(in_damage),
            );
            self.narrate_diffs(&before, lines, false);
            let final_damage = match out {
                RelayVar::Damage(d) => d,
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    self.sync_from_mirrors();
                    return;
                }
                RelayVar::Unit => {
                    self.sync_from_mirrors();
                    return;
                }
                _ => in_damage,
            };
            {
                let hooks = self.hooks.as_mut().unwrap();
                let b = if target.side == 0 {
                    &mut hooks.state.player_battlers[target.slot as usize]
                } else {
                    &mut hooks.state.opponent_battlers[target.slot as usize]
                };
                b.take_damage(final_damage);
                hooks.mv.last_damage = final_damage;
            }
            let target_side = match side {
                Side::Player => Side::Enemy,
                Side::Enemy => Side::Player,
            };
            self.trigger_attack_fx(
                side,
                target_side,
                VfxKind::for_skill(skill),
                Some(u32::from(final_damage)),
                was_crit,
                eff_sign,
            );
            narrate(&mut self.log, lines, format!("{final_damage} damage!"));
            // Keep the pools synced so the faint checks read live HP.
            self.sync_from_mirrors();
        } else if skill.ron {
            let target_side = match side {
                Side::Player => Side::Enemy,
                Side::Enemy => Side::Player,
            };
            let vfx_kind = VfxKind::for_skill(skill);
            let fx_target = match vfx_kind {
                VfxKind::Heal | VfxKind::Buff => side,
                _ => target_side,
            };
            self.trigger_attack_fx(side, fx_target, vfx_kind, None, false, 0);
        }

        if !skill.ron && !matches!(skill.category, SkillCategory::Damage) {
            self.sync_from_mirrors();
            self.apply_table_skill(side, skill, lines);
            self.sync_to_mirrors();
        }

        // DamagingHit (secondary effects: InflictStatus riders etc.) — fired
        // after any landed hit, damaging or not, so a power-0 status skill's
        // riders still run.
        let before = snap_mirrors(self.hooks.as_ref().unwrap());
        let last_damage = self.hooks.as_ref().unwrap().mv.last_damage;
        self.fire(
            Event::DamagingHit,
            effects,
            target,
            source,
            RelayVar::Damage(last_damage),
        );
        self.narrate_diffs(&before, lines, false);

        // AfterMove (per-action cleanup: self-chips, volatiles).
        let before = snap_mirrors(self.hooks.as_ref().unwrap());
        self.fire(Event::AfterMove, effects, target, source, RelayVar::Unit);
        self.narrate_diffs(&before, lines, false);

        self.sync_from_mirrors();
    }

    /// Whether the skill's RON record subscribes to `event`.
    fn subscribes(&self, skill_id: &str, event: Event) -> bool {
        self.hooks
            .as_ref()
            .is_some_and(|h| h.subscribes(skill_id, event))
    }

    /// The end-of-action residual: the acting combatant's status record's
    /// `Residual` hooks (poison chip etc., v2-a), its held-item record's
    /// `Residual` hooks (Leftovers-style heal, v2-e), and the active
    /// weather's `FieldResidual` hooks with this side as the target (v2-e —
    /// so on a full round each side ticks once). No-op without hooks.
    fn residual(
        &mut self,
        side: Side,
        last_existing_effect: Option<EffectId>,
        lines: &mut VecDeque<String>,
    ) {
        if self.hooks.is_none() {
            return;
        }
        // The mirror must see the action's results first (a v1-path action
        // mutates the Combatant directly).
        self.sync_to_mirrors();
        let who = HookState::battler_ref(side);

        // 1. The persistent status's residual (v2-a).
        let status_id = {
            let hooks = self.hooks.as_ref().unwrap();
            hooks
                .battler(side)
                .status
                .clone()
                .and_then(|hooks::StatusId(idx)| {
                    hooks.rules.status_names.get(idx as usize).cloned()
                })
        };
        if let Some(source_id) = status_id {
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            self.fire_record(&source_id, Event::Residual, who);
            self.narrate_diffs(&before, lines, true);
        }

        // 2. The held item's + equipped passive items' residuals (v2-e).
        let mut item_ids: Vec<String> = Vec::new();
        {
            let owner = match side {
                Side::Player => &self.party[self.active],
                Side::Enemy => &self.enemy,
            };
            if let Some(held) = &owner.held_item {
                item_ids.push(held.clone());
            }
            for eff in &owner.passive_effects {
                if !item_ids.contains(eff) {
                    item_ids.push(eff.clone());
                }
            }
        }
        for item_id in item_ids {
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            self.fire_record(&item_id, Event::Residual, who);
            self.narrate_diffs(&before, lines, false);
        }

        // 3. The weather's field residual (v2-e).
        if let Some(weather) = self.weather.clone() {
            let before = snap_mirrors(self.hooks.as_ref().unwrap());
            self.fire_record(&weather, Event::FieldResidual, who);
            self.narrate_diffs(&before, lines, false);
        }

        // A positive amount counts the holder's completed actions. Zero denotes
        // an untimed volatile, which still clears on switch or battle end.
        if let (Some(hooks), Some(last)) = (&mut self.hooks, last_existing_effect) {
            hooks.effects.retain_mut(|effect| {
                if effect.host != who || effect.id.0 > last.0 || effect.kind.amount == 0 {
                    return true;
                }
                effect.kind.amount -= 1;
                effect.kind.amount != 0
            });
        }

        self.sync_from_mirrors();
    }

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
