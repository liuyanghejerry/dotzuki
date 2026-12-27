impl Battle {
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
        let h = self.hooks.as_mut().unwrap();
        h.mv = Default::default();
        h.mv.move_missed = true;
        self.fire_synced(
            Event::OnMiss,
            &miss_effects,
            target,
            source,
            RelayVar::Unit,
            lines,
            false,
        );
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
        // Keep the mirror snapshot aligned with the authoritative Combatant
        // after non-RON table skills (so `hooks().battler(...)` never goes stale).
        self.sync_to_mirrors();
    }

}
